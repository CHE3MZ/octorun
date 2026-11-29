//! `octorun token` - create a runner token.

use super::scope_for;
use crate::cli::{Cli, TokenArgs};
use crate::error::Result;
use crate::github::{Client, Repository, Scope, TokenKind, resolve_tokens_with};

/// Create a runner registration or removal token.
///
/// The token is printed on its own to stdout so it can be captured.
///
/// # Errors
///
/// Returns an error if the repository, target, or token cannot be resolved.
pub fn run(cli: &Cli, args: &TokenArgs) -> Result<()> {
    let (host, scope) = resolve_scope(cli, args)?;
    let tokens = resolve_tokens_with(cli.token.as_deref(), &host)?;
    let api = Client::with_tokens(&host, tokens)?;
    print_token(&api, &scope, kind(args))
}

fn resolve_scope(cli: &Cli, args: &TokenArgs) -> Result<(String, Scope)> {
    let repository = match &cli.repo {
        Some(reference) => Repository::parse(reference)?,
        None => Repository::current()?,
    };
    let scope = scope_for(&repository, args.org.as_deref(), args.enterprise.as_deref())?;
    Ok((repository.host().to_owned(), scope))
}

fn kind(args: &TokenArgs) -> TokenKind {
    if args.remove {
        TokenKind::Remove
    } else {
        TokenKind::Registration
    }
}

fn print_token(api: &Client, scope: &Scope, kind: TokenKind) -> Result<()> {
    let token = api.runner_token(scope, kind)?;
    println!("{token}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use clap::Parser;

    use super::{kind, print_token, resolve_scope};
    use crate::cli::{Cli, Command};
    use crate::github::{Client, Scope, TokenKind};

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

    #[test]
    fn prints_the_registration_token() {
        let (base, server) = serve(r#"{"token":"registration-token"}"#);
        let client = Client::with_base_url(base, "secret").unwrap();
        let scope = Scope::Repository {
            owner: "acme".to_owned(),
            name: "app".to_owned(),
        };

        print_token(&client, &scope, TokenKind::Registration).unwrap();
        server.join().unwrap();
    }

    #[test]
    fn prints_the_removal_token() {
        let (base, server) = serve(r#"{"token":"removal-token"}"#);
        let client = Client::with_base_url(base, "secret").unwrap();
        let scope = Scope::Organization("acme".to_owned());

        print_token(&client, &scope, TokenKind::Remove).unwrap();
        server.join().unwrap();
    }

    #[test]
    fn selects_the_token_kind() {
        let cli = Cli::try_parse_from(["octorun", "token"]).unwrap();
        let Command::Token(args) = &cli.command else {
            panic!("expected token");
        };
        assert_eq!(kind(args), TokenKind::Registration);

        let cli = Cli::try_parse_from(["octorun", "token", "--remove"]).unwrap();
        let Command::Token(args) = &cli.command else {
            panic!("expected token");
        };
        assert_eq!(kind(args), TokenKind::Remove);
    }

    #[test]
    fn resolves_the_requested_scope() {
        let cli = Cli::try_parse_from(["octorun", "-r", "acme/app", "token"]).unwrap();
        let Command::Token(args) = &cli.command else {
            panic!("expected token");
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
}
