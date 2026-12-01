//! Subcommand handlers and dispatch.

pub mod create;
pub mod list;
pub mod monitor;
pub mod remove;
pub mod restart;
pub mod start;
pub mod stop;
pub mod temp;
pub mod token;

mod cleanup;
mod dry_run;

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::cli::{Cli, Command};
use crate::error::{Error, Result};
use crate::github::{Client, Repository, Scope, TokenKind, resolve_tokens_with};
use crate::runner::config;

/// Dispatch a parsed [`Cli`] to the matching subcommand handler.
///
/// # Errors
///
/// Returns an error if the selected subcommand fails.
pub fn run(cli: &Cli) -> Result<()> {
    if cli.dry_run {
        return dry_run::run(cli);
    }

    match &cli.command {
        Command::Create(args) => create::run(cli, args),
        Command::Remove(args) => remove::run(cli, args),
        Command::Start(args) => start::run(cli, args),
        Command::Stop => stop::run(cli),
        Command::Restart(args) => restart::run(cli, args),
        Command::Monitor => monitor::run(cli),
        Command::List(args) => list::run(cli, args),
        Command::Token(args) => token::run(cli, args),
        Command::Temp(args) => temp::run(cli, args),
    }
}

pub(crate) fn validate_name(name: &str) -> Result<()> {
    if name.is_empty() || name == "." || name == ".." || name.contains('/') || name.contains('\\') {
        return Err(Error::Config(format!("invalid runner name `{name}`")));
    }
    Ok(())
}

/// Return a trimmed, non-empty explicit token.
#[must_use]
pub(crate) fn explicit_token(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .map(str::to_owned)
}

#[must_use]
pub(crate) fn runner_dir(cli: &Cli) -> PathBuf {
    cli.dir
        .clone()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(&cli.name)
}

/// Write `text` and a newline to stdout.
///
/// A closed stdout (for example `octorun list | head`) does not count as an error.
pub(crate) fn write_stdout(text: &str) -> Result<()> {
    let mut stdout = io::stdout().lock();
    write_line(&mut stdout, text)?;
    match stdout.flush() {
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        Err(error) => Err(error.into()),
        Ok(()) => Ok(()),
    }
}

fn write_line(writer: &mut impl Write, text: &str) -> io::Result<()> {
    match writeln!(writer, "{text}") {
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        result => result,
    }
}

pub(crate) fn scope_for(
    repository: &Repository,
    org: Option<&str>,
    enterprise: Option<&str>,
) -> Result<Scope> {
    match (org, enterprise) {
        (Some(_), Some(_)) => Err(Error::Config(
            "--org and --enterprise cannot be used together".to_owned(),
        )),
        (Some(organization), None) => Ok(Scope::Organization(organization.to_owned())),
        (None, Some(enterprise)) => Ok(Scope::Enterprise(enterprise.to_owned())),
        (None, None) => Ok(Scope::Repository {
            owner: repository.owner().to_owned(),
            name: repository.name().to_owned(),
        }),
    }
}

/// Resolve the repository, host, and scope from the CLI.
///
/// # Errors
///
/// Returns an error if the repository cannot be determined or the scope is
/// invalid.
pub(crate) fn resolve_repository(
    cli: &Cli,
    org: Option<&str>,
    enterprise: Option<&str>,
) -> Result<(String, Scope)> {
    let repository = match &cli.repo {
        Some(reference) => Repository::parse(reference)?,
        None => Repository::current()?,
    };
    let scope = scope_for(&repository, org, enterprise)?;
    Ok((repository.host().to_owned(), scope))
}

#[must_use]
pub(crate) fn runner_url(host: &str, scope: &Scope) -> String {
    match scope {
        Scope::Repository { owner, name } => format!("https://{host}/{owner}/{name}"),
        Scope::Organization(organization) => format!("https://{host}/{organization}"),
        Scope::Enterprise(enterprise) => format!("https://{host}/enterprises/{enterprise}"),
    }
}

/// Deregister the runner in `dir` from GitHub.
///
/// When `removal_token` is supplied it is passed straight to the configuration
/// script, otherwise a removal token is requested through the API using
/// `api_token`.
///
/// # Errors
///
/// Returns an error if the token cannot be resolved or the configuration
/// script fails.
pub(crate) fn deregister(
    dir: &Path,
    host: &str,
    scope: &Scope,
    api_token: Option<&str>,
    removal_token: Option<&str>,
) -> Result<()> {
    if let Some(token) = explicit_token(removal_token) {
        return config::remove(dir, &token);
    }
    let tokens = resolve_tokens_with(api_token, host)?;
    let api = Client::with_tokens(host, tokens)?;
    deregister_with(&api, dir, scope)
}

fn deregister_with(api: &Client, dir: &Path, scope: &Scope) -> Result<()> {
    let removal_token = api.runner_token(scope, TokenKind::Remove)?;
    config::remove(dir, &removal_token)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::path::PathBuf;

    use clap::Parser;

    use super::{
        deregister, deregister_with, explicit_token, runner_dir, runner_url, scope_for,
        validate_name, write_line,
    };
    use crate::cli::Cli;
    use crate::error::Error;
    use crate::github::{Client, Repository, Scope};

    struct FailingWriter(std::io::ErrorKind);

    impl Write for FailingWriter {
        fn write(&mut self, _buffer: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::from(self.0))
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn treats_a_broken_pipe_as_success() {
        let mut writer = FailingWriter(std::io::ErrorKind::BrokenPipe);
        assert!(write_line(&mut writer, "hello").is_ok());
    }

    #[test]
    fn reports_other_write_errors() {
        let mut writer = FailingWriter(std::io::ErrorKind::Other);
        assert!(write_line(&mut writer, "hello").is_err());
    }

    #[test]
    fn writes_a_line() {
        let mut buffer = Vec::new();
        write_line(&mut buffer, "hello").unwrap();
        assert_eq!(buffer, b"hello\n");
    }

    #[test]
    fn rejects_unsafe_runner_names() {
        for name in ["", ".", "..", "a/b", "a\\b"] {
            assert!(
                validate_name(name).is_err(),
                "expected `{name}` to be rejected"
            );
        }
        assert!(validate_name("actions-runner").is_ok());
    }

    #[test]
    fn explicit_token_trims_and_ignores_empty() {
        assert_eq!(explicit_token(Some("  value  ")), Some("value".to_owned()));
        assert_eq!(explicit_token(Some("   ")), None);
        assert_eq!(explicit_token(None), None);
    }

    #[test]
    fn builds_runner_dir_from_cli() {
        let cli = Cli::try_parse_from(["octorun", "-d", "work", "-n", "fast", "start"]).unwrap();
        assert_eq!(runner_dir(&cli), PathBuf::from("work").join("fast"));
    }

    #[test]
    fn defaults_to_repository_scope() {
        let repository = Repository::parse("acme/app").unwrap();
        let scope = scope_for(&repository, None, None).unwrap();

        assert_eq!(
            scope,
            Scope::Repository {
                owner: "acme".to_owned(),
                name: "app".to_owned(),
            }
        );
        assert_eq!(
            runner_url("github.com", &scope),
            "https://github.com/acme/app"
        );
    }

    #[test]
    fn organization_overrides_repository() {
        let repository = Repository::parse("acme/app").unwrap();
        let scope = scope_for(&repository, Some("acme-org"), None).unwrap();

        assert_eq!(scope, Scope::Organization("acme-org".to_owned()));
        assert_eq!(
            runner_url("github.com", &scope),
            "https://github.com/acme-org"
        );
    }

    #[test]
    fn enterprise_overrides_repository() {
        let repository = Repository::parse("acme/app").unwrap();
        let scope = scope_for(&repository, None, Some("acme-inc")).unwrap();

        assert_eq!(scope, Scope::Enterprise("acme-inc".to_owned()));
        assert_eq!(
            runner_url("github.example.com", &scope),
            "https://github.example.com/enterprises/acme-inc"
        );
    }

    #[test]
    fn rejects_org_with_enterprise() {
        let repository = Repository::parse("acme/app").unwrap();

        assert!(matches!(
            scope_for(&repository, Some("acme-org"), Some("acme-inc")),
            Err(Error::Config(_))
        ));
    }

    #[test]
    fn deregisters_a_runner_with_a_removal_token() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join(if cfg!(windows) {
            "config.cmd"
        } else {
            "config.sh"
        });

        #[cfg(unix)]
        fs::write(&script, "#!/bin/sh\nprintf '%s\\n' \"$@\" > args.txt\n").unwrap();
        #[cfg(windows)]
        fs::write(&script, "@echo off\r\n(echo %*) > args.txt\r\n").unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            let mut permissions = fs::metadata(&script).unwrap().permissions();
            permissions.set_mode(0o755);
            fs::set_permissions(&script, permissions).unwrap();
        }

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0_u8; 512];
            let _ = stream.read(&mut buffer);
            let body = r#"{"token":"remove-token"}"#;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            stream.flush().unwrap();
        });
        let client = Client::with_base_url(base, "token").unwrap();
        let scope = Scope::Organization("acme".to_owned());

        deregister_with(&client, dir.path(), &scope).unwrap();
        server.join().unwrap();

        let args = fs::read_to_string(dir.path().join("args.txt")).unwrap();
        assert!(args.contains("remove"));
        assert!(args.contains("--token"));
        assert!(args.contains("remove-token"));
    }

    #[test]
    fn deregisters_with_an_explicit_removal_token() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join(if cfg!(windows) {
            "config.cmd"
        } else {
            "config.sh"
        });

        #[cfg(unix)]
        fs::write(&script, "#!/bin/sh\nprintf '%s\\n' \"$@\" > args.txt\n").unwrap();
        #[cfg(windows)]
        fs::write(&script, "@echo off\r\n(echo %*) > args.txt\r\n").unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            let mut permissions = fs::metadata(&script).unwrap().permissions();
            permissions.set_mode(0o755);
            fs::set_permissions(&script, permissions).unwrap();
        }

        let scope = Scope::Organization("acme".to_owned());
        deregister(
            dir.path(),
            "github.com",
            &scope,
            None,
            Some("supplied-remove-token"),
        )
        .unwrap();

        let args = fs::read_to_string(dir.path().join("args.txt")).unwrap();
        assert!(args.contains("remove"));
        assert!(args.contains("--token"));
        assert!(args.contains("supplied-remove-token"));
    }
}
