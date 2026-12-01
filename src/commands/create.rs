//! `octorun create` — create a new runner.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use super::cleanup::{DirGuard, cancel_flag};
use super::{runner_dir, runner_url, validate_name};
use crate::cli::{Cli, CreateArgs, RunnerArgs};
use crate::error::{Error, Result};
use crate::github::{Client, Scope, TokenKind, resolve_tokens_with};
use crate::runner::RunnerPlatform;
use crate::runner::config::{self, Options};
use crate::runner::install;
use crate::runner::process;

/// Details about a runner that was just created.
#[derive(Debug)]
pub(crate) struct Context {
    pub runner_dir: PathBuf,
    pub host: String,
    pub scope: Scope,
}

/// Create a runner from the given arguments.
///
/// With `--no-configuration`, download and extract the runner and write the
/// `.gitignore`, then skip registration and configuration.
///
/// # Errors
///
/// Returns an error if the repository, target, or token cannot be resolved, the
/// runner files cannot be installed, or the configuration script fails.
pub fn run(cli: &Cli, args: &CreateArgs) -> Result<()> {
    let cancelled = cancel_flag()?;
    let mut guard = DirGuard::new(runner_dir(cli));

    if args.no_configuration {
        let platform = resolve_platform(&args.runner)?;
        let runner_dir = prepare_dir(cli, &args.runner, Some(&cancelled))?;
        let api = Client::anonymous("github.com")?;
        install_runner(&api, &args.runner, &runner_dir, platform, Some(&cancelled))?;

        guard.disarm();
        tracing::info!(
            "downloaded runner `{}` to {} without configuring it",
            cli.name,
            runner_dir.display()
        );
        return Ok(());
    }

    let context = prepare(cli, &args.runner, false, Some(&cancelled), true)?;
    guard.disarm();

    tracing::info!(
        "runner `{}` is ready at {}",
        cli.name,
        context.runner_dir.display()
    );
    Ok(())
}

/// Install and configure a runner, returning the details needed to manage it.
///
/// `cancel` lets a caller stop long downloads, and `cleanup_on_error` removes
/// the runner directory and any registration when setup fails.
///
/// # Errors
///
/// Returns [`Error::Cancelled`] when cancellation is requested, or an error if
/// the repository, target, or token cannot be resolved, the runner files cannot
/// be installed, or the configuration script fails.
pub(crate) fn prepare(
    cli: &Cli,
    args: &RunnerArgs,
    ephemeral: bool,
    cancel: Option<&AtomicBool>,
    cleanup_on_error: bool,
) -> Result<Context> {
    prepare_with(
        cli,
        args,
        ephemeral,
        cancel,
        cleanup_on_error,
        default_client,
    )
}

/// Build the API client used to fetch the runner release and tokens.
///
/// # Errors
///
/// Returns an error if no API token can be found or the client cannot be built.
pub(crate) fn default_client(cli: &Cli, host: &str) -> Result<Client> {
    let tokens = resolve_tokens_with(cli.token.as_deref(), host)?;
    Client::with_tokens(host, tokens)
}

pub(crate) fn prepare_with(
    cli: &Cli,
    args: &RunnerArgs,
    ephemeral: bool,
    cancel: Option<&AtomicBool>,
    cleanup_on_error: bool,
    client_for: impl FnOnce(&Cli, &str) -> Result<Client>,
) -> Result<Context> {
    check_dir(cli, args)?;

    let (host, scope) = super::resolve_repository(
        cli,
        args.scope.org.as_deref(),
        args.scope.enterprise.as_deref(),
    )?;
    let url = runner_url(&host, &scope);
    let platform = resolve_platform(args)?;

    check_cancel(cancel)?;
    let api = if super::explicit_token(args.runner_token.as_deref()).is_some() {
        Client::anonymous(&host)?
    } else {
        client_for(cli, &host)?
    };
    check_existing_runner(&api, cli, args, &scope)?;

    let release_api = release_client(&host, args.location.as_deref())?;
    let runner_dir = prepare_dir(cli, args, cancel)?;

    prepare_runner(
        &api,
        release_api.as_ref(),
        cli,
        args,
        runner_dir,
        &host,
        scope,
        url,
        platform,
        ephemeral,
        cleanup_on_error,
        cancel,
    )
}

/// The runner binaries are published on github.com even for enterprise scopes.
fn release_client(host: &str, location: Option<&str>) -> Result<Option<Client>> {
    if location.is_none() && host != "github.com" {
        Ok(Some(Client::anonymous("github.com")?))
    } else {
        Ok(None)
    }
}

/// Fail early when a runner with the same name is already registered.
///
/// The check is skipped with `--overwrite` and when a registration token is
/// supplied, since neither case needs the API.
fn check_existing_runner(api: &Client, cli: &Cli, args: &RunnerArgs, scope: &Scope) -> Result<()> {
    if args.overwrite || super::explicit_token(args.runner_token.as_deref()).is_some() {
        return Ok(());
    }
    if let Some(existing) = api.runner_named(scope, &cli.name)? {
        return Err(Error::Config(format!(
            "a runner named `{}` already exists at this scope; use --overwrite to replace it",
            existing.name
        )));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn prepare_runner(
    api: &Client,
    release_api: Option<&Client>,
    cli: &Cli,
    args: &RunnerArgs,
    runner_dir: PathBuf,
    host: &str,
    scope: Scope,
    url: String,
    platform: RunnerPlatform,
    ephemeral: bool,
    cleanup_on_error: bool,
    cancel: Option<&AtomicBool>,
) -> Result<Context> {
    if let Err(error) = install_runner(
        release_api.unwrap_or(api),
        args,
        &runner_dir,
        platform,
        cancel,
    ) {
        if cleanup_on_error {
            cleanup_partial(&runner_dir, host, &scope, cli.token.as_deref());
        }
        return Err(error);
    }

    check_cancel(cancel)?;
    let registration_token = match super::explicit_token(args.runner_token.as_deref()) {
        Some(token) => token,
        None => api.runner_token(&scope, TokenKind::Registration)?,
    };
    check_cancel(cancel)?;

    let options = Options {
        url,
        token: registration_token,
        name: cli.name.clone(),
        replace: args.overwrite,
        labels: args.labels.clone(),
        ephemeral,
    };

    if let Err(error) = config::configure(&runner_dir, &options) {
        if cleanup_on_error || cancel.is_some_and(|flag| flag.load(Ordering::SeqCst)) {
            cleanup_partial(&runner_dir, host, &scope, cli.token.as_deref());
        }
        return Err(error);
    }

    if let Err(error) = check_cancel(cancel) {
        cleanup_partial(&runner_dir, host, &scope, cli.token.as_deref());
        return Err(error);
    }

    Ok(Context {
        runner_dir,
        host: host.to_owned(),
        scope,
    })
}

fn check_dir(cli: &Cli, args: &RunnerArgs) -> Result<PathBuf> {
    validate_name(&cli.name)?;
    let runner_dir = runner_dir(cli);
    if runner_dir.exists() && !args.overwrite {
        return Err(Error::Config(format!(
            "runner directory `{}` already exists; use --overwrite to replace it",
            runner_dir.display()
        )));
    }
    Ok(runner_dir)
}

fn prepare_dir(cli: &Cli, args: &RunnerArgs, cancel: Option<&AtomicBool>) -> Result<PathBuf> {
    let runner_dir = check_dir(cli, args)?;
    check_cancel(cancel)?;

    if let Some(parent) = runner_dir.parent() {
        fs::create_dir_all(parent)?;
    }

    if runner_dir.exists() {
        if let Some(pid) = process::stop_if_running(&runner_dir)? {
            tracing::debug!(
                "stopped runner `{}` (pid {pid}) before replacing it",
                cli.name
            );
        }
        fs::remove_dir_all(&runner_dir)?;
        tracing::info!("removed existing runner directory {}", runner_dir.display());
    }

    Ok(runner_dir)
}

pub(crate) fn resolve_platform(args: &RunnerArgs) -> Result<RunnerPlatform> {
    match args.platform {
        Some(platform) => Ok(platform),
        None => RunnerPlatform::detect(),
    }
}

fn install_runner(
    api: &Client,
    args: &RunnerArgs,
    runner_dir: &Path,
    platform: RunnerPlatform,
    cancel: Option<&AtomicBool>,
) -> Result<()> {
    fs::create_dir_all(runner_dir)?;
    write_gitignore(runner_dir)?;
    install::install(api, args.location.as_deref(), runner_dir, platform, cancel)
}

fn check_cancel(cancel: Option<&AtomicBool>) -> Result<()> {
    if cancel.is_some_and(|flag| flag.load(Ordering::SeqCst)) {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}

fn write_gitignore(dir: &Path) -> Result<()> {
    fs::write(dir.join(".gitignore"), "*\n")?;
    Ok(())
}

fn cleanup_partial(dir: &Path, host: &str, scope: &Scope, api_token: Option<&str>) {
    if dir.join(".runner").exists()
        && let Err(error) = super::deregister(dir, host, scope, api_token, None)
    {
        tracing::warn!("could not deregister runner: {error}");
    }

    if let Err(error) = fs::remove_dir_all(dir)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(
            "could not remove runner directory {}: {error}",
            dir.display()
        );
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::path::{Path, PathBuf};

    use clap::Parser;
    use flate2::Compression;
    use flate2::write::GzEncoder;

    use super::{
        install_runner, prepare_dir, prepare_runner, prepare_with, release_client,
        resolve_platform, write_gitignore,
    };
    use crate::cli::{Cli, Command, RunnerArgs};
    use crate::github::{Client, Scope};
    use crate::runner::{RunnerPlatform, process};

    fn create_args(dir: &Path, archive: &Path) -> (Cli, RunnerArgs) {
        let cli = Cli::try_parse_from([
            "octorun",
            "-r",
            "acme/app",
            "-t",
            "secret",
            "-d",
            dir.to_str().unwrap(),
            "-n",
            "runner",
            "create",
            "-l",
            archive.to_str().unwrap(),
            "-p",
            "linux-amd64",
        ])
        .unwrap();
        let args = match &cli.command {
            Command::Create(args) => args.runner.clone(),
            _ => panic!("expected create"),
        };
        (cli, args)
    }

    fn append_file(
        builder: &mut tar::Builder<&mut GzEncoder<Vec<u8>>>,
        name: &str,
        mode: u32,
        body: &str,
    ) {
        let data = body.as_bytes();
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(mode);
        header.set_cksum();
        builder.append_data(&mut header, name, data).unwrap();
    }

    fn runner_archive(exit_code: i32) -> Vec<u8> {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
        {
            let mut builder = tar::Builder::new(&mut encoder);
            append_file(
                &mut builder,
                "config.sh",
                0o755,
                &format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > args.txt\nexit {exit_code}\n"),
            );
            append_file(
                &mut builder,
                "config.cmd",
                0o644,
                &format!("@echo off\r\n(echo %*) > args.txt\r\nexit /b {exit_code}\r\n"),
            );
            append_file(&mut builder, "run.sh", 0o755, "#!/bin/sh\nexit 0\n");
            append_file(&mut builder, "run.cmd", 0o644, "@exit /b 0\r\n");
            builder.finish().unwrap();
        }
        encoder.finish().unwrap()
    }

    fn write_archive(dir: &Path, exit_code: i32) -> PathBuf {
        let archive = dir.join("runner.tar.gz");
        fs::write(&archive, runner_archive(exit_code)).unwrap();
        archive
    }

    fn serve_registration_token() -> (String, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0_u8; 512];
            let _ = stream.read(&mut buffer);
            let body = r#"{"token":"registration-token"}"#;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            stream.flush().unwrap();
        });
        (format!("http://{address}"), handle)
    }

    fn serve_sequence(bodies: &[&'static str]) -> (String, std::thread::JoinHandle<()>) {
        let bodies: Vec<&'static str> = bodies.to_vec();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            for body in bodies {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buffer = [0_u8; 512];
                let _ = stream.read(&mut buffer);
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
                stream.flush().unwrap();
            }
        });
        (format!("http://{address}"), handle)
    }

    fn request_context(dir: &Path, archive: &Path) -> (Cli, RunnerArgs, PathBuf) {
        let (cli, args) = create_args(dir, archive);
        let runner_dir = dir.join("runner");
        (cli, args, runner_dir)
    }

    #[test]
    fn ignores_the_runner_directory_contents() {
        let dir = tempfile::tempdir().unwrap();
        write_gitignore(dir.path()).unwrap();

        assert_eq!(
            fs::read_to_string(dir.path().join(".gitignore")).unwrap(),
            "*\n"
        );
    }

    #[test]
    fn prepare_dir_refuses_to_replace_without_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let (cli, args) = create_args(dir.path(), &dir.path().join("runner.tar.gz"));
        fs::create_dir_all(dir.path().join("runner")).unwrap();

        assert!(prepare_dir(&cli, &args, None).is_err());
    }

    #[test]
    fn prepare_dir_replaces_with_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let (cli, mut args) = create_args(dir.path(), &dir.path().join("runner.tar.gz"));
        let runner_dir = dir.path().join("runner");
        fs::create_dir_all(&runner_dir).unwrap();
        fs::write(runner_dir.join("old"), b"old").unwrap();
        args.overwrite = true;

        assert_eq!(prepare_dir(&cli, &args, None).unwrap(), runner_dir);
        assert!(!runner_dir.exists());
    }

    #[test]
    fn prepare_dir_rejects_invalid_names() {
        let dir = tempfile::tempdir().unwrap();
        let cli = Cli::try_parse_from([
            "octorun",
            "-d",
            dir.path().to_str().unwrap(),
            "-n",
            "..",
            "create",
        ])
        .unwrap();
        let Command::Create(args) = &cli.command else {
            panic!("expected create");
        };

        assert!(prepare_dir(&cli, &args.runner, None).is_err());
    }

    #[test]
    fn resolves_the_requested_or_detected_platform() {
        let dir = tempfile::tempdir().unwrap();
        let (_, mut args) = create_args(dir.path(), &dir.path().join("runner.tar.gz"));
        assert_eq!(resolve_platform(&args).unwrap(), RunnerPlatform::LinuxAmd64);

        args.platform = None;
        assert_eq!(
            resolve_platform(&args).unwrap(),
            RunnerPlatform::detect().unwrap()
        );
    }

    #[test]
    fn prepares_a_registered_runner() {
        let dir = tempfile::tempdir().unwrap();
        let archive = write_archive(dir.path(), 0);
        let (cli, args, runner_dir) = request_context(dir.path(), &archive);
        let (base, server) = serve_registration_token();
        let client = Client::with_base_url(base, "secret").unwrap();
        let scope = Scope::Repository {
            owner: "acme".to_owned(),
            name: "app".to_owned(),
        };

        let context = prepare_runner(
            &client,
            None,
            &cli,
            &args,
            runner_dir.clone(),
            "github.com",
            scope,
            "https://github.com/acme/app".to_owned(),
            RunnerPlatform::LinuxAmd64,
            false,
            true,
            None,
        )
        .unwrap();
        server.join().unwrap();

        assert_eq!(context.runner_dir, runner_dir);
        assert_eq!(
            fs::read_to_string(runner_dir.join(".gitignore")).unwrap(),
            "*\n"
        );
        let recorded = fs::read_to_string(runner_dir.join("args.txt")).unwrap();
        assert!(recorded.contains("--url"));
        assert!(recorded.contains("https://github.com/acme/app"));
        assert!(recorded.contains("--token"));
        assert!(recorded.contains("registration-token"));
    }

    #[test]
    fn prepares_a_runner_with_an_injected_client() {
        let dir = tempfile::tempdir().unwrap();
        let archive = write_archive(dir.path(), 0);
        let (cli, args) = create_args(dir.path(), &archive);
        let (base, server) = serve_sequence(&[
            r#"{"total_count":0,"runners":[]}"#,
            r#"{"token":"registration-token"}"#,
        ]);

        let context = prepare_with(&cli, &args, false, None, true, |_, _| {
            Client::with_base_url(&base, "secret")
        })
        .unwrap();
        server.join().unwrap();

        assert_eq!(
            fs::read_to_string(context.runner_dir.join(".gitignore")).unwrap(),
            "*\n"
        );
        assert!(context.runner_dir.join("args.txt").exists());
    }

    #[test]
    fn rejects_a_duplicate_runner_name() {
        let dir = tempfile::tempdir().unwrap();
        let archive = write_archive(dir.path(), 0);
        let (cli, args) = create_args(dir.path(), &archive);
        let (base, server) = serve_sequence(&[
            r#"{"total_count":1,"runners":[{"id":1,"name":"runner","os":"Linux","status":"online","busy":false}]}"#,
        ]);

        let error = prepare_with(&cli, &args, false, None, true, |_, _| {
            Client::with_base_url(&base, "secret")
        })
        .unwrap_err();
        server.join().unwrap();

        assert!(
            matches!(error, crate::error::Error::Config(message) if message.contains("already exists"))
        );
    }

    #[test]
    fn cleans_up_when_configuration_fails() {
        let dir = tempfile::tempdir().unwrap();
        let archive = write_archive(dir.path(), 1);
        let (cli, args, runner_dir) = request_context(dir.path(), &archive);
        let (base, server) = serve_registration_token();
        let client = Client::with_base_url(base, "secret").unwrap();

        let error = prepare_runner(
            &client,
            None,
            &cli,
            &args,
            runner_dir.clone(),
            "github.com",
            Scope::Organization("acme".to_owned()),
            "https://github.com/acme".to_owned(),
            RunnerPlatform::LinuxAmd64,
            false,
            true,
            None,
        )
        .unwrap_err();
        server.join().unwrap();

        assert!(matches!(error, crate::error::Error::Command(_)));
        assert!(!runner_dir.exists());
    }

    #[test]
    fn keeps_the_directory_when_cleanup_is_not_requested() {
        let dir = tempfile::tempdir().unwrap();
        let archive = write_archive(dir.path(), 1);
        let (cli, args, runner_dir) = request_context(dir.path(), &archive);
        let (base, server) = serve_registration_token();
        let client = Client::with_base_url(base, "secret").unwrap();

        let error = prepare_runner(
            &client,
            None,
            &cli,
            &args,
            runner_dir.clone(),
            "github.com",
            Scope::Organization("acme".to_owned()),
            "https://github.com/acme".to_owned(),
            RunnerPlatform::LinuxAmd64,
            false,
            false,
            None,
        )
        .unwrap_err();
        server.join().unwrap();

        assert!(matches!(error, crate::error::Error::Command(_)));
        assert!(runner_dir.exists());
    }

    #[test]
    fn installs_a_local_runner_archive() {
        let dir = tempfile::tempdir().unwrap();
        let archive = write_archive(dir.path(), 0);
        let runner_dir = dir.path().join("runner");
        let client = Client::anonymous("github.com").unwrap();

        install_runner(
            &client,
            &create_args(dir.path(), &archive).1,
            &runner_dir,
            RunnerPlatform::LinuxAmd64,
            None,
        )
        .unwrap();

        assert!(runner_dir.join("config.sh").exists());
        assert_eq!(
            fs::read_to_string(runner_dir.join(".gitignore")).unwrap(),
            "*\n"
        );
    }

    #[test]
    fn prepares_a_runner_with_a_supplied_registration_token() {
        let dir = tempfile::tempdir().unwrap();
        let archive = write_archive(dir.path(), 0);
        let cli = Cli::try_parse_from([
            "octorun",
            "-r",
            "acme/app",
            "-d",
            dir.path().to_str().unwrap(),
            "-n",
            "runner",
            "create",
            "--runner-token",
            "supplied-registration-token",
            "-l",
            archive.to_str().unwrap(),
            "-p",
            "linux-amd64",
        ])
        .unwrap();
        let Command::Create(args) = &cli.command else {
            panic!("expected create");
        };
        let args = args.runner.clone();
        let runner_dir = dir.path().join("runner");

        let context = prepare_with(&cli, &args, false, None, true, |_, _| {
            Client::with_base_url("http://127.0.0.1:1", "unused")
        })
        .unwrap();

        assert_eq!(context.runner_dir, runner_dir);
        let recorded = fs::read_to_string(runner_dir.join("args.txt")).unwrap();
        assert!(recorded.contains("--token"));
        assert!(recorded.contains("supplied-registration-token"));
    }

    fn sleeping_run_script() -> &'static str {
        #[cfg(unix)]
        {
            "#!/bin/sh\nexec sleep 30\n"
        }
        #[cfg(windows)]
        {
            "@ping -n 30 127.0.0.1 >NUL\r\n"
        }
    }

    fn write_run_script(dir: &Path) {
        let path = dir.join(if cfg!(windows) { "run.cmd" } else { "run.sh" });
        fs::write(&path, sleeping_run_script()).unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            let mut permissions = fs::metadata(&path).unwrap().permissions();
            permissions.set_mode(0o755);
            fs::set_permissions(&path, permissions).unwrap();
        }
    }

    #[test]
    fn checks_the_directory_before_calling_the_api() {
        let dir = tempfile::tempdir().unwrap();
        let runner_dir = dir.path().join("runner");
        fs::create_dir_all(&runner_dir).unwrap();
        fs::write(runner_dir.join("marker"), b"keep").unwrap();
        let (cli, args) = create_args(dir.path(), &dir.path().join("runner.tar.gz"));

        let error = prepare_with(&cli, &args, false, None, true, |_, _| {
            panic!("the API must not be called when the directory exists")
        })
        .unwrap_err();

        assert!(matches!(error, crate::error::Error::Config(_)));
        assert!(runner_dir.join("marker").exists());
    }

    #[test]
    fn keeps_an_existing_directory_when_validation_fails() {
        let dir = tempfile::tempdir().unwrap();
        let runner_dir = dir.path().join("runner");
        fs::create_dir_all(&runner_dir).unwrap();
        fs::write(runner_dir.join("marker"), b"keep").unwrap();
        let cli = Cli::try_parse_from([
            "octorun",
            "-r",
            "not-a-repo",
            "-d",
            dir.path().to_str().unwrap(),
            "-n",
            "runner",
            "create",
            "-o",
        ])
        .unwrap();
        let Command::Create(args) = &cli.command else {
            panic!("expected create");
        };

        let error = prepare_with(&cli, &args.runner, false, None, true, |_, _| {
            panic!("the API must not be called when the repository is invalid")
        })
        .unwrap_err();

        assert!(matches!(error, crate::error::Error::Config(_)));
        assert!(runner_dir.join("marker").exists());
    }

    #[test]
    fn cleans_up_when_installation_fails() {
        let dir = tempfile::tempdir().unwrap();
        let bad_archive = dir.path().join("runner.rar");
        fs::write(&bad_archive, b"not an archive").unwrap();
        let (cli, args) = create_args(dir.path(), &bad_archive);
        let runner_dir = dir.path().join("runner");
        let client = Client::anonymous("github.com").unwrap();

        let error = prepare_runner(
            &client,
            None,
            &cli,
            &args,
            runner_dir.clone(),
            "github.com",
            Scope::Organization("acme".to_owned()),
            "https://github.com/acme".to_owned(),
            RunnerPlatform::LinuxAmd64,
            false,
            true,
            None,
        )
        .unwrap_err();

        assert!(matches!(error, crate::error::Error::UnsupportedArchive(_)));
        assert!(!runner_dir.exists());
    }

    #[test]
    fn stops_a_running_runner_before_replacing_it() {
        let dir = tempfile::tempdir().unwrap();
        let runner_dir = dir.path().join("runner");
        fs::create_dir_all(&runner_dir).unwrap();
        write_run_script(&runner_dir);
        let mut child = process::spawn(&runner_dir).unwrap();
        let (cli, mut args) = create_args(dir.path(), &dir.path().join("runner.tar.gz"));
        args.overwrite = true;

        assert_eq!(prepare_dir(&cli, &args, None).unwrap(), runner_dir);
        assert!(!runner_dir.exists());
        let _ = child.wait();
    }

    #[test]
    fn downloads_the_runner_release_from_github_for_enterprise_hosts() {
        assert!(release_client("github.com", None).unwrap().is_none());
        assert!(
            release_client("github.example.com", Some("runner.tar.gz"))
                .unwrap()
                .is_none()
        );
        assert!(
            release_client("github.example.com", None)
                .unwrap()
                .is_some()
        );
    }
}
