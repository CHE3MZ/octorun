//! `--dry-run` planning output.

use clap::ValueEnum;

use crate::cli::{Cli, Command, RemoveArgs, RunnerArgs, TokenArgs, TokenType};
use crate::error::{Error, Result};
use crate::runner::RunnerPlatform;

use super::create::resolve_platform;
use super::remove::config_script;
use super::{resolve_repository, runner_dir, runner_url};

/// Print what the selected command would do without making any changes.
pub(crate) fn run(cli: &Cli) -> Result<()> {
    match &cli.command {
        Command::Create(args) => {
            if args.no_configuration {
                download(cli, &args.runner)
            } else {
                create(cli, &args.runner, false)
            }
        }
        Command::Temp(args) => create(cli, &args.runner, args.ephemeral),
        Command::Remove(args) => remove(cli, args),
        Command::Start(args) => {
            if args.interactive {
                tracing::info!("would run runner `{}` in the foreground", cli.name);
            } else {
                tracing::info!(
                    "would start runner `{}` at {}",
                    cli.name,
                    runner_dir(cli).display()
                );
            }
            Ok(())
        }
        Command::Stop => {
            tracing::info!(
                "would stop the runner recorded at {}",
                runner_dir(cli).display()
            );
            Ok(())
        }
        Command::Restart(args) => {
            let only_running = if args.if_running {
                " if it is running"
            } else {
                ""
            };
            tracing::info!(
                "would restart runner `{}` at {}{only_running}",
                cli.name,
                runner_dir(cli).display()
            );
            Ok(())
        }
        Command::Monitor => {
            let log = crate::runner::process::log_path(&runner_dir(cli));
            tracing::info!("would follow {}", log.display());
            Ok(())
        }
        Command::List(args) => {
            let (host, scope) = resolve_repository(
                cli,
                args.scope.org.as_deref(),
                args.scope.enterprise.as_deref(),
            )?;
            tracing::info!("would list the runners for {}", runner_url(&host, &scope));
            Ok(())
        }
        Command::Token(args) => token(cli, args),
    }
}

fn create(cli: &Cli, args: &RunnerArgs, ephemeral: bool) -> Result<()> {
    super::validate_name(&cli.name)?;
    let (host, scope) = resolve_repository(
        cli,
        args.scope.org.as_deref(),
        args.scope.enterprise.as_deref(),
    )?;
    let platform = resolve_platform(args)?;

    tracing::info!(
        "would create runner `{}` for {} ({}) at {}",
        cli.name,
        runner_url(&host, &scope),
        platform_name(platform),
        runner_dir(cli).display()
    );
    if let Some(location) = &args.location {
        tracing::info!("would install the runner from {location}");
    } else {
        tracing::info!(
            "would download the latest {} runner",
            platform_name(platform)
        );
    }
    if args.runner_token.is_some() {
        tracing::info!("would register it with the supplied registration token");
    } else {
        tracing::info!("would request a registration token from the GitHub API");
    }
    if let Some(labels) = &args.labels {
        tracing::info!("would add the labels {labels}");
    }
    if ephemeral {
        tracing::info!("would run a single job, then remove it");
    }
    Ok(())
}

fn download(cli: &Cli, args: &RunnerArgs) -> Result<()> {
    super::validate_name(&cli.name)?;
    let platform = resolve_platform(args)?;
    tracing::info!(
        "would download the latest {} runner to {} without registering",
        platform_name(platform),
        runner_dir(cli).display()
    );
    Ok(())
}

fn remove(cli: &Cli, args: &RemoveArgs) -> Result<()> {
    super::validate_name(&cli.name)?;
    let dir = runner_dir(cli);
    if !dir.exists() {
        return Err(Error::Config(format!(
            "runner directory `{}` does not exist",
            dir.display()
        )));
    }

    tracing::info!("would remove runner `{}` at {}", cli.name, dir.display());
    if config_script(&dir).exists() {
        let (host, scope) = resolve_repository(
            cli,
            args.scope.org.as_deref(),
            args.scope.enterprise.as_deref(),
        )?;
        tracing::info!(
            "would stop it if running and deregister it from {}",
            runner_url(&host, &scope)
        );
    } else {
        tracing::info!("would delete the directory without deregistering");
    }
    Ok(())
}

fn token(cli: &Cli, args: &TokenArgs) -> Result<()> {
    let (host, scope) = resolve_repository(
        cli,
        args.scope.org.as_deref(),
        args.scope.enterprise.as_deref(),
    )?;
    tracing::info!(
        "would create a {} token for {}",
        kind_name(args.kind),
        runner_url(&host, &scope)
    );
    Ok(())
}

fn platform_name(platform: RunnerPlatform) -> String {
    platform.to_possible_value().map_or_else(
        || format!("{platform:?}"),
        |value| value.get_name().to_owned(),
    )
}

fn kind_name(kind: TokenType) -> String {
    kind.to_possible_value()
        .map_or_else(|| format!("{kind:?}"), |value| value.get_name().to_owned())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use clap::Parser;

    use super::run;
    use crate::cli::Cli;

    fn cli(args: &[&str]) -> Cli {
        let mut all = vec!["octorun"];
        all.extend_from_slice(args);
        Cli::try_parse_from(all).unwrap()
    }

    fn temp_dir() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    fn create_cli(dir: &Path) -> Cli {
        cli(&[
            "--dry-run",
            "-r",
            "acme/app",
            "-d",
            dir.to_str().unwrap(),
            "-n",
            "demo",
            "create",
            "-p",
            "linux-amd64",
        ])
    }

    #[test]
    fn create_dry_run_writes_nothing() {
        let dir = temp_dir();

        run(&create_cli(dir.path())).unwrap();

        assert!(!dir.path().join("demo").exists());
    }

    #[test]
    fn commands_run_honours_dry_run() {
        let dir = temp_dir();

        crate::commands::run(&create_cli(dir.path())).unwrap();

        assert!(!dir.path().join("demo").exists());
    }

    #[test]
    fn create_from_location_and_labels() {
        let dir = temp_dir();
        let cli = cli(&[
            "--dry-run",
            "-r",
            "acme/app",
            "-d",
            dir.path().to_str().unwrap(),
            "-n",
            "demo",
            "create",
            "-l",
            "runner.tar.gz",
            "--labels",
            "a,b",
        ]);

        run(&cli).unwrap();
    }

    #[test]
    fn create_with_runner_token_and_detected_platform() {
        let dir = temp_dir();
        let cli = cli(&[
            "--dry-run",
            "-r",
            "acme/app",
            "-d",
            dir.path().to_str().unwrap(),
            "-n",
            "demo",
            "create",
            "--runner-token",
            "secret",
        ]);

        run(&cli).unwrap();
    }

    #[test]
    fn create_without_configuration() {
        let dir = temp_dir();
        let cli = cli(&[
            "--dry-run",
            "-d",
            dir.path().to_str().unwrap(),
            "-n",
            "demo",
            "create",
            "--no-configuration",
        ]);

        run(&cli).unwrap();

        assert!(!dir.path().join("demo").exists());
    }

    #[test]
    fn temp_dry_run() {
        let dir = temp_dir();
        let cli = cli(&[
            "--dry-run",
            "-r",
            "acme/app",
            "-d",
            dir.path().to_str().unwrap(),
            "-n",
            "demo",
            "temp",
            "--ephemeral",
            "-p",
            "linux-amd64",
        ]);

        run(&cli).unwrap();
    }

    #[test]
    fn lifecycle_dry_runs() {
        for args in [
            vec!["--dry-run", "-n", "demo", "start"],
            vec!["--dry-run", "-n", "demo", "start", "-i"],
            vec!["--dry-run", "-n", "demo", "stop"],
            vec!["--dry-run", "-n", "demo", "restart"],
            vec!["--dry-run", "-n", "demo", "restart", "--if-running"],
            vec!["--dry-run", "-n", "demo", "monitor"],
        ] {
            run(&cli(&args)).unwrap();
        }
    }

    #[test]
    fn list_and_token_dry_runs() {
        run(&cli(&["--dry-run", "-r", "acme/app", "list"])).unwrap();
        run(&cli(&["--dry-run", "-r", "acme/app", "token"])).unwrap();
        run(&cli(&[
            "--dry-run",
            "-r",
            "acme/app",
            "token",
            "--kind",
            "removal",
        ]))
        .unwrap();
    }

    #[test]
    fn remove_with_config_script_keeps_the_directory() {
        let dir = temp_dir();
        let runner = dir.path().join("runner");
        fs::create_dir_all(&runner).unwrap();
        let script = if cfg!(windows) {
            "config.cmd"
        } else {
            "config.sh"
        };
        fs::write(runner.join(script), b"stub").unwrap();
        let cli = cli(&[
            "--dry-run",
            "-r",
            "acme/app",
            "-d",
            dir.path().to_str().unwrap(),
            "-n",
            "runner",
            "remove",
        ]);

        run(&cli).unwrap();

        assert!(runner.exists());
    }

    #[test]
    fn remove_without_config_script_keeps_the_directory() {
        let dir = temp_dir();
        let runner = dir.path().join("runner");
        fs::create_dir_all(&runner).unwrap();
        let cli = cli(&[
            "--dry-run",
            "-r",
            "acme/app",
            "-d",
            dir.path().to_str().unwrap(),
            "-n",
            "runner",
            "remove",
        ]);

        run(&cli).unwrap();

        assert!(runner.exists());
    }

    #[test]
    fn remove_missing_directory_fails() {
        let dir = temp_dir();
        let cli = cli(&[
            "--dry-run",
            "-r",
            "acme/app",
            "-d",
            dir.path().to_str().unwrap(),
            "-n",
            "missing",
            "remove",
        ]);

        assert!(run(&cli).is_err());
    }
}
