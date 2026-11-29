//! `octorun list` - list the runners registered with GitHub.

use console::colors_enabled;
use tabled::Table;
use tabled::Tabled;
use tabled::settings::{Color, Style};

use super::scope_for;
use crate::cli::{Cli, ListArgs};
use crate::error::Result;
use crate::github::{Client, Repository, Scope, SelfHostedRunner, resolve_tokens_with};

/// List the runners registered in the selected scope.
///
/// # Errors
///
/// Returns an error if the repository, token, or runner list cannot be resolved.
pub fn run(cli: &Cli, args: &ListArgs) -> Result<()> {
    let (host, scope) = resolve_scope(cli, args)?;
    let tokens = resolve_tokens_with(cli.token.as_deref(), &host)?;
    let api = Client::with_tokens(&host, tokens)?;
    report(&api, &scope)
}

fn resolve_scope(cli: &Cli, args: &ListArgs) -> Result<(String, Scope)> {
    let repository = match &cli.repo {
        Some(reference) => Repository::parse(reference)?,
        None => Repository::current()?,
    };
    let scope = scope_for(&repository, args.org.as_deref(), args.enterprise.as_deref())?;
    Ok((repository.host().to_owned(), scope))
}

fn report(api: &Client, scope: &Scope) -> Result<()> {
    let runners = api.runners(scope)?;
    if runners.is_empty() {
        tracing::info!("no runners found");
        return Ok(());
    }

    let palette = colors_enabled().then(Palette::for_terminal);
    println!("{}", render(&runners, palette));
    Ok(())
}

/// A row in the runner table.
#[derive(Tabled)]
struct Row<'a> {
    #[tabled(rename = "Name")]
    name: &'a str,
    #[tabled(rename = "Status")]
    status: &'a str,
    #[tabled(rename = "Platform")]
    platform: &'a str,
}

/// Colours applied to the runner table.
struct Palette {
    text: Color,
    running: Color,
    stopped: Color,
    platform: Color,
}

const WHITE: (u8, u8, u8) = (255, 255, 255);
const GRAY: (u8, u8, u8) = (128, 128, 128);

impl Palette {
    /// Pick colours for the current terminal.
    fn for_terminal() -> Self {
        if crate::ui::truecolor() {
            Self::rgb()
        } else {
            Self::ansi()
        }
    }

    fn rgb() -> Self {
        let success = crate::ui::SUCCESS;
        let failure = crate::ui::FAILURE;
        Self {
            text: Color::rgb_fg(WHITE.0, WHITE.1, WHITE.2),
            running: Color::rgb_fg(success.0, success.1, success.2),
            stopped: Color::rgb_fg(failure.0, failure.1, failure.2),
            platform: Color::rgb_fg(GRAY.0, GRAY.1, GRAY.2),
        }
    }

    fn ansi() -> Self {
        Self {
            text: Color::FG_WHITE,
            running: Color::FG_GREEN,
            stopped: Color::FG_RED,
            platform: Color::FG_BRIGHT_BLACK,
        }
    }
}

fn render(runners: &[SelfHostedRunner], palette: Option<Palette>) -> Table {
    let rows: Vec<Row<'_>> = runners
        .iter()
        .map(|runner| Row {
            name: &runner.name,
            status: status(runner),
            platform: &runner.os,
        })
        .collect();

    let mut table = Table::new(rows);
    table.with(Style::rounded());

    if let Some(Palette {
        text,
        running,
        stopped,
        platform,
    }) = palette
    {
        table.with(text);
        for (index, runner) in runners.iter().enumerate() {
            let row = index + 1;
            let color = if is_running(runner) {
                &running
            } else {
                &stopped
            };
            table.modify((row, 1), color);
            table.modify((row, 2), &platform);
        }
    }

    table
}

fn is_running(runner: &SelfHostedRunner) -> bool {
    runner.status == "online"
}

fn status(runner: &SelfHostedRunner) -> &'static str {
    if is_running(runner) {
        "running"
    } else {
        "stopped"
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use clap::Parser;

    use super::{Palette, render, report, resolve_scope};
    use crate::cli::{Cli, Command};
    use crate::github::{Client, Scope, SelfHostedRunner};

    fn runner(name: &str, os: &str, status: &str) -> SelfHostedRunner {
        SelfHostedRunner {
            id: 1,
            name: name.to_owned(),
            os: os.to_owned(),
            status: status.to_owned(),
            busy: false,
        }
    }

    fn serve(body: &'static str) -> (String, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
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
        });
        (format!("http://{address}"), handle)
    }

    fn sample() -> [SelfHostedRunner; 2] {
        [
            runner("alpha", "Linux", "online"),
            runner("beta", "Windows", "offline"),
        ]
    }

    #[test]
    fn renders_the_runner_table() {
        let table = render(&sample(), None).to_string();

        for expected in [
            "Name", "Status", "Platform", "alpha", "running", "beta", "stopped", "Linux", "Windows",
        ] {
            assert!(table.contains(expected), "missing {expected} in {table}");
        }
        assert!(!table.contains('\u{1b}'), "plain table contains ansi");
    }

    #[test]
    fn uses_the_rounded_style() {
        let table = render(&sample(), None).to_string();

        assert!(
            table.contains('╭') && table.contains('╰'),
            "not rounded: {table}"
        );
    }

    #[test]
    fn colours_the_statuses() {
        let table = render(&sample(), Some(Palette::rgb())).to_string();

        assert!(table.contains("38;2;35;209;139"), "running is not green");
        assert!(table.contains("38;2;255;92;92"), "stopped is not red");
        assert!(table.contains("38;2;255;255;255"), "text is not white");
        assert!(table.contains("38;2;128;128;128"), "platform is not gray");
    }

    #[test]
    fn falls_back_to_ansi_colours() {
        let table = render(&sample(), Some(Palette::ansi())).to_string();

        assert!(table.contains("\u{1b}[32m"), "running is not green");
        assert!(table.contains("\u{1b}[31m"), "stopped is not red");
        assert!(table.contains("\u{1b}[37m"), "text is not white");
        assert!(table.contains("\u{1b}[90m"), "platform is not gray");
    }

    #[test]
    fn picks_a_palette_for_the_terminal() {
        let _ = Palette::for_terminal();
    }

    #[test]
    fn resolves_the_requested_scope() {
        let cli = Cli::try_parse_from(["octorun", "-r", "acme/app", "list"]).unwrap();
        let Command::List(args) = &cli.command else {
            panic!("expected list");
        };

        let (host, scope) = resolve_scope(&cli, args).unwrap();

        assert_eq!(host, "github.com");
        assert_eq!(
            scope,
            Scope::Repository {
                owner: "acme".to_owned(),
                name: "app".to_owned(),
            }
        );
    }

    #[test]
    fn reports_the_runners_from_the_api() {
        let (base, server) = serve(
            r#"{"total_count":1,"runners":[{"id":7,"name":"alpha","os":"Linux","status":"online","busy":false}]}"#,
        );
        let client = Client::with_base_url(base, "secret").unwrap();
        let scope = Scope::Repository {
            owner: "acme".to_owned(),
            name: "app".to_owned(),
        };

        report(&client, &scope).unwrap();
        server.join().unwrap();
    }

    #[test]
    fn reports_when_there_are_no_runners() {
        let (base, server) = serve(r#"{"total_count":0,"runners":[]}"#);
        let client = Client::with_base_url(base, "secret").unwrap();
        let scope = Scope::Organization("acme".to_owned());

        report(&client, &scope).unwrap();
        server.join().unwrap();
    }
}
