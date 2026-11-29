//! A small GitHub REST client for runner operations.

use std::thread;
use std::time::Duration;

use reqwest::StatusCode;
use reqwest::blocking::{Client as HttpClient, RequestBuilder, Response};
use reqwest::header::{ACCEPT, AUTHORIZATION, RETRY_AFTER};
use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::error::{Error, Result};

const API_VERSION: &str = "2022-11-28";
const ACCEPT_JSON: &str = "application/vnd.github+json";
const MAX_ATTEMPTS: u32 = 3;
const BACKOFF: Duration = Duration::from_millis(200);

/// The scope a runner is registered in.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Scope {
    /// A single repository.
    Repository {
        /// Repository owner.
        owner: String,
        /// Repository name.
        name: String,
    },
    /// An organization.
    Organization(String),
    /// An enterprise.
    Enterprise(String),
}

impl Scope {
    fn path(&self) -> String {
        match self {
            Self::Repository { owner, name } => format!("repos/{owner}/{name}"),
            Self::Organization(organization) => format!("orgs/{organization}"),
            Self::Enterprise(enterprise) => format!("enterprises/{enterprise}"),
        }
    }
}

/// The kind of runner token to request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum TokenKind {
    /// Token used to register a new runner.
    Registration,
    /// Token used to remove an existing runner.
    Remove,
}

impl TokenKind {
    fn path(self) -> &'static str {
        match self {
            Self::Registration => "registration-token",
            Self::Remove => "remove-token",
        }
    }
}

/// The latest release of the `actions/runner` repository.
#[derive(Debug, Clone, Deserialize)]
#[non_exhaustive]
pub struct Release {
    /// The release tag, e.g. `v2.300.0`.
    #[serde(rename = "tag_name")]
    pub tag_name: String,
    /// Assets attached to the release.
    #[serde(default)]
    pub assets: Vec<ReleaseAsset>,
}

/// A release asset, including its GitHub-published digest.
#[derive(Debug, Clone, Deserialize)]
#[non_exhaustive]
pub struct ReleaseAsset {
    /// Asset file name.
    pub name: String,
    /// Digest in the form `sha256:<hex>`, when GitHub provides one.
    pub digest: Option<String>,
    /// URL used to download the asset.
    pub browser_download_url: String,
}

impl Release {
    /// The tag with any leading `v` removed.
    #[must_use]
    pub fn version(&self) -> &str {
        self.tag_name.trim_start_matches('v')
    }

    /// Find an asset by file name.
    #[must_use]
    pub fn asset(&self, name: &str) -> Option<&ReleaseAsset> {
        self.assets.iter().find(|asset| asset.name == name)
    }
}

/// A self hosted runner registered with GitHub.
#[derive(Debug, Clone, Deserialize)]
#[non_exhaustive]
pub struct SelfHostedRunner {
    /// Unique identifier for the runner.
    pub id: u64,
    /// Runner name.
    pub name: String,
    /// Operating system, for example `Linux`.
    pub os: String,
    /// Connection status, `online` or `offline`.
    pub status: String,
    /// Whether the runner is currently running a job.
    pub busy: bool,
}

/// The paginated response from the runners endpoint.
#[derive(Deserialize)]
struct RunnerList {
    total_count: u64,
    runners: Vec<SelfHostedRunner>,
}

/// GitHub REST client used for runner operations.
pub struct Client {
    http: HttpClient,
    base_url: String,
    tokens: Vec<String>,
}

impl Client {
    /// Create a client for `host` with a single token.
    ///
    /// # Errors
    ///
    /// Returns an error if the HTTP client cannot be built.
    pub fn new(host: &str, token: impl Into<String>) -> Result<Self> {
        Self::with_tokens(host, vec![token.into()])
    }

    /// Create a client for `host` with tokens to try in order.
    ///
    /// `github.com` uses the public API. Any other host is treated as a GitHub
    /// Enterprise instance served from `/api/v3`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::MissingToken`] for an empty token list, or an error if
    /// the HTTP client cannot be built.
    pub fn with_tokens(host: &str, tokens: Vec<String>) -> Result<Self> {
        let base_url = if host == "github.com" {
            "https://api.github.com".to_owned()
        } else {
            format!("https://{host}/api/v3")
        };
        Self::with_base_urls(base_url, tokens)
    }

    /// Create a client with an explicit API base URL and a single token.
    ///
    /// # Errors
    ///
    /// Returns an error if the HTTP client cannot be built.
    pub fn with_base_url(base_url: impl Into<String>, token: impl Into<String>) -> Result<Self> {
        Self::with_base_urls(base_url, vec![token.into()])
    }

    /// Create a client with an explicit API base URL and tokens to try in order.
    ///
    /// # Errors
    ///
    /// Returns [`Error::MissingToken`] for an empty token list, or an error if
    /// the HTTP client cannot be built.
    pub fn with_base_urls(base_url: impl Into<String>, tokens: Vec<String>) -> Result<Self> {
        if tokens.is_empty() {
            return Err(Error::MissingToken);
        }
        Self::build(base_url, tokens)
    }

    /// Create a client that sends no token.
    ///
    /// Public endpoints such as the `actions/runner` releases accept anonymous
    /// requests.
    ///
    /// # Errors
    ///
    /// Returns an error if the HTTP client cannot be built.
    pub fn anonymous(host: &str) -> Result<Self> {
        let base_url = if host == "github.com" {
            "https://api.github.com".to_owned()
        } else {
            format!("https://{host}/api/v3")
        };
        Self::build(base_url, Vec::new())
    }

    fn build(base_url: impl Into<String>, tokens: Vec<String>) -> Result<Self> {
        let http = HttpClient::builder()
            .user_agent(concat!("octorun/", env!("CARGO_PKG_VERSION")))
            .timeout(Duration::from_secs(30))
            .build()?;

        Ok(Self {
            http,
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            tokens,
        })
    }

    /// Fetch the latest `actions/runner` release.
    ///
    /// # Errors
    ///
    /// Returns an error if the request fails or the response is not successful.
    pub fn latest_runner_release(&self) -> Result<Release> {
        let base = &self.base_url;
        let url = format!("{base}/repos/actions/runner/releases/latest");
        self.send(|token| Self::authorized(self.http.get(url.clone()), token))
    }

    /// Request a runner token for `scope`.
    ///
    /// # Errors
    ///
    /// Returns an error if the request fails, the response is not successful,
    /// or the returned token is empty.
    pub fn runner_token(&self, scope: &Scope, kind: TokenKind) -> Result<String> {
        #[derive(Deserialize)]
        struct Token {
            token: String,
        }

        let base = &self.base_url;
        let scope = scope.path();
        let kind = kind.path();
        let url = format!("{base}/{scope}/actions/runners/{kind}");
        let body = serde_json::json!({});

        let Token { token } =
            self.send(|token| Self::authorized(self.http.post(url.clone()).json(&body), token))?;

        if token.is_empty() {
            return Err(Error::Api(
                "GitHub returned an empty runner token".to_owned(),
            ));
        }
        Ok(token)
    }

    /// List the self hosted runners registered in `scope`.
    ///
    /// # Errors
    ///
    /// Returns an error if a request fails or the response is not successful.
    pub fn runners(&self, scope: &Scope) -> Result<Vec<SelfHostedRunner>> {
        let base = &self.base_url;
        let scope = scope.path();
        let mut runners = Vec::new();
        let mut page = 1_u32;

        loop {
            let url = format!("{base}/{scope}/actions/runners?per_page=100&page={page}");
            let list: RunnerList =
                self.send(|token| Self::authorized(self.http.get(url.clone()), token))?;
            let received = list.runners.len();
            runners.extend(list.runners);
            if received == 0 || runners.len() as u64 >= list.total_count {
                break;
            }
            page += 1;
        }

        Ok(runners)
    }

    /// Find a self hosted runner named `name` in `scope`.
    ///
    /// Returns `None` when no runner matches.
    ///
    /// # Errors
    ///
    /// Returns an error if the request fails or the response is not successful.
    pub fn runner_named(&self, scope: &Scope, name: &str) -> Result<Option<SelfHostedRunner>> {
        let base = &self.base_url;
        let scope = scope.path();
        let mut url = reqwest::Url::parse(&format!("{base}/{scope}/actions/runners"))
            .map_err(|error| Error::Api(error.to_string()))?;
        url.query_pairs_mut()
            .append_pair("per_page", "1")
            .append_pair("name", name);
        let url = url.to_string();

        let list: RunnerList =
            self.send(|token| Self::authorized(self.http.get(url.clone()), token))?;

        Ok(list.runners.into_iter().find(|runner| runner.name == name))
    }

    fn send<T: DeserializeOwned>(
        &self,
        build: impl Fn(Option<&str>) -> RequestBuilder,
    ) -> Result<T> {
        if self.tokens.is_empty() {
            return decode(Self::send_with_retries(|| build(None))?);
        }

        let mut last_unauthorized = None;

        for token in &self.tokens {
            let response = Self::send_with_retries(|| build(Some(token)))?;
            if response.status() == StatusCode::UNAUTHORIZED {
                tracing::debug!("GitHub rejected a token, trying the next one");
                last_unauthorized = Some(response);
                continue;
            }
            return decode(response);
        }

        match last_unauthorized {
            Some(response) => decode(response),
            None => Err(Error::MissingToken),
        }
    }

    fn send_with_retries(build: impl Fn() -> RequestBuilder) -> Result<Response> {
        let mut attempt = 0;
        loop {
            attempt += 1;
            match build().send() {
                Ok(response) => {
                    if is_retryable_status(response.status()) && attempt < MAX_ATTEMPTS {
                        let delay = retry_delay(&response, attempt);
                        tracing::debug!("retrying GitHub request after {delay:?}");
                        drop(response);
                        thread::sleep(delay);
                    } else {
                        return Ok(response);
                    }
                }
                Err(error) if retryable_transport(&error) && attempt < MAX_ATTEMPTS => {
                    let delay = backoff(attempt);
                    tracing::debug!("retrying GitHub request after {delay:?}: {error}");
                    thread::sleep(delay);
                }
                Err(error) => return Err(error.into()),
            }
        }
    }

    fn authorized(request: RequestBuilder, token: Option<&str>) -> RequestBuilder {
        let request = request
            .header(ACCEPT, ACCEPT_JSON)
            .header("X-GitHub-Api-Version", API_VERSION);
        match token {
            Some(token) => request.header(AUTHORIZATION, format!("Bearer {token}")),
            None => request,
        }
    }
}

fn is_retryable_status(status: StatusCode) -> bool {
    status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error()
}

fn retryable_transport(error: &reqwest::Error) -> bool {
    error.is_timeout() || error.is_connect() || error.is_request()
}

fn backoff(attempt: u32) -> Duration {
    BACKOFF.saturating_mul(attempt)
}

fn retry_delay(response: &Response, attempt: u32) -> Duration {
    response
        .headers()
        .get(RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map_or_else(
            || backoff(attempt),
            |seconds| Duration::from_secs(seconds.min(5)),
        )
}

fn decode<T: DeserializeOwned>(response: Response) -> Result<T> {
    let status = response.status();
    if !status.is_success() {
        let code = status.as_u16();
        let body = response.text().unwrap_or_default();
        let body = body.trim();
        return Err(Error::Api(format!(
            "request failed with status {code}: {body}"
        )));
    }
    Ok(response.json()?)
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::thread::JoinHandle;

    use super::{Client, Release, Scope, TokenKind};
    use crate::error::Error;

    fn serve_sequence(responses: Vec<(&'static str, String)>) -> (String, JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();

        let handle = std::thread::spawn(move || {
            let mut requests = Vec::new();
            for (status, body) in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let request = read_request(&mut stream);
                requests.push(String::from_utf8_lossy(&request).into_owned());

                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(response.as_bytes()).unwrap();
                stream.flush().unwrap();
            }
            requests
        });

        (format!("http://{address}"), handle)
    }

    fn serve_once(status: &'static str, body: &str) -> (String, JoinHandle<Vec<String>>) {
        serve_sequence(vec![(status, body.to_owned())])
    }

    fn read_request(stream: &mut TcpStream) -> Vec<u8> {
        let mut data = Vec::new();
        let mut buffer = [0_u8; 1024];

        loop {
            let read = match stream.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(read) => read,
            };
            data.extend_from_slice(&buffer[..read]);

            if let Some(header_end) = data.windows(4).position(|window| window == b"\r\n\r\n") {
                let header_len = header_end + 4;
                let headers = String::from_utf8_lossy(&data[..header_end]).to_ascii_lowercase();
                let content_length = headers
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:"))
                    .and_then(|value| value.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                if data.len() >= header_len + content_length {
                    break;
                }
            }
        }

        data
    }

    #[test]
    fn fetches_latest_runner_release() {
        let (base, server) = serve_once("200 OK", r#"{"tag_name":"v2.300.0"}"#);
        let client = Client::with_base_url(base, "secret").unwrap();

        let release = client.latest_runner_release().unwrap();
        let requests = server.join().unwrap();
        let request = &requests[0];

        assert_eq!(release.version(), "2.300.0");
        assert!(request.starts_with("GET /repos/actions/runner/releases/latest "));
        assert!(
            request
                .to_ascii_lowercase()
                .contains("authorization: bearer secret")
        );
    }

    #[test]
    fn anonymous_client_omits_authorization() {
        let (base, server) = serve_once("200 OK", r#"{"tag_name":"v2.300.0"}"#);
        let client = Client::build(base, Vec::new()).unwrap();

        let release = client.latest_runner_release().unwrap();
        let requests = server.join().unwrap();

        assert_eq!(release.version(), "2.300.0");
        assert!(!requests[0].to_ascii_lowercase().contains("authorization"));
    }

    #[test]
    fn requests_repository_registration_token() {
        let (base, server) = serve_once("200 OK", r#"{"token":"runner-token"}"#);
        let client = Client::with_base_url(base, "secret").unwrap();
        let scope = Scope::Repository {
            owner: "acme".to_owned(),
            name: "app".to_owned(),
        };

        let token = client
            .runner_token(&scope, TokenKind::Registration)
            .unwrap();
        let requests = server.join().unwrap();
        let request = &requests[0];

        assert_eq!(token, "runner-token");
        assert!(request.starts_with("POST /repos/acme/app/actions/runners/registration-token "));
    }

    #[test]
    fn reports_api_errors() {
        let (base, server) = serve_once("403 Forbidden", r#"{"message":"forbidden"}"#);
        let client = Client::with_base_url(base, "secret").unwrap();

        let error = client.latest_runner_release().unwrap_err();
        server.join().unwrap();

        match error {
            Error::Api(message) => {
                assert!(message.contains("403") && message.contains("forbidden"));
            }
            other => panic!("expected api error, got {other:?}"),
        }
    }

    #[test]
    fn retries_server_errors() {
        let (base, server) = serve_sequence(vec![
            ("500 Internal Server Error", "try again".to_owned()),
            ("200 OK", r#"{"tag_name":"v2.300.0"}"#.to_owned()),
        ]);
        let client = Client::with_base_url(base, "secret").unwrap();

        let release = client.latest_runner_release().unwrap();
        let requests = server.join().unwrap();

        assert_eq!(release.version(), "2.300.0");
        assert_eq!(requests.len(), 2);
    }

    #[test]
    fn falls_back_to_the_next_token() {
        let (base, server) = serve_sequence(vec![
            (
                "401 Unauthorized",
                r#"{"message":"bad credentials"}"#.to_owned(),
            ),
            ("200 OK", r#"{"tag_name":"v2.300.0"}"#.to_owned()),
        ]);
        let client =
            Client::with_base_urls(base, vec!["bad".to_owned(), "good".to_owned()]).unwrap();

        let release = client.latest_runner_release().unwrap();
        let requests = server.join().unwrap();

        assert_eq!(release.version(), "2.300.0");
        assert!(
            requests[0]
                .to_ascii_lowercase()
                .contains("authorization: bearer bad")
        );
        assert!(
            requests[1]
                .to_ascii_lowercase()
                .contains("authorization: bearer good")
        );
    }

    #[test]
    fn finds_release_assets() {
        let release: Release = serde_json::from_str(
            r#"{"tag_name":"v1","assets":[{"name":"runner.zip","digest":"sha256:abc","browser_download_url":"https://example.com/runner.zip"}]}"#,
        )
        .unwrap();

        assert_eq!(
            release.asset("runner.zip").unwrap().digest.as_deref(),
            Some("sha256:abc")
        );
        assert!(release.asset("missing.zip").is_none());
    }

    #[test]
    fn builds_scope_paths() {
        assert_eq!(
            Scope::Repository {
                owner: "acme".to_owned(),
                name: "app".to_owned(),
            }
            .path(),
            "repos/acme/app"
        );
        assert_eq!(Scope::Organization("acme".to_owned()).path(), "orgs/acme");
        assert_eq!(
            Scope::Enterprise("acme".to_owned()).path(),
            "enterprises/acme"
        );
    }

    #[test]
    fn builds_token_kinds() {
        assert_eq!(TokenKind::Registration.path(), "registration-token");
        assert_eq!(TokenKind::Remove.path(), "remove-token");
    }

    #[test]
    fn requires_at_least_one_token() {
        assert!(matches!(
            Client::with_base_urls("http://localhost", Vec::new()),
            Err(Error::MissingToken)
        ));
    }

    #[test]
    fn builds_authenticated_and_anonymous_clients() {
        assert!(Client::new("github.com", "token").is_ok());
        assert!(Client::with_tokens("github.example.com", vec!["token".to_owned()]).is_ok());
        assert!(Client::with_base_url("http://localhost", "token").is_ok());
        assert!(Client::anonymous("github.com").is_ok());
        assert!(Client::anonymous("github.example.com").is_ok());
    }

    #[test]
    fn rejects_empty_runner_tokens() {
        let (base, server) = serve_once("200 OK", r#"{"token":""}"#);
        let client = Client::with_base_url(base, "secret").unwrap();
        let scope = Scope::Organization("acme".to_owned());

        let error = client
            .runner_token(&scope, TokenKind::Registration)
            .unwrap_err();
        server.join().unwrap();

        assert!(matches!(error, Error::Api(message) if message.contains("empty")));
    }

    #[test]
    fn reports_when_every_token_is_rejected() {
        let (base, server) = serve_sequence(vec![
            ("401 Unauthorized", r#"{"message":"bad"}"#.to_owned()),
            ("401 Unauthorized", r#"{"message":"bad"}"#.to_owned()),
        ]);
        let client = Client::with_base_urls(base, vec!["a".to_owned(), "b".to_owned()]).unwrap();

        let error = client.latest_runner_release().unwrap_err();
        server.join().unwrap();

        assert!(matches!(error, Error::Api(_)));
    }

    #[test]
    fn lists_self_hosted_runners_across_pages() {
        let (base, server) = serve_sequence(vec![
            (
                "200 OK",
                r#"{"total_count":2,"runners":[{"id":1,"name":"alpha","os":"Linux","status":"online","busy":false}]}"#
                    .to_owned(),
            ),
            (
                "200 OK",
                r#"{"total_count":2,"runners":[{"id":2,"name":"beta","os":"Windows","status":"offline","busy":false}]}"#
                    .to_owned(),
            ),
        ]);
        let client = Client::with_base_url(base, "secret").unwrap();
        let scope = Scope::Repository {
            owner: "acme".to_owned(),
            name: "app".to_owned(),
        };

        let runners = client.runners(&scope).unwrap();
        let requests = server.join().unwrap();

        assert_eq!(runners.len(), 2);
        assert_eq!(runners[0].name, "alpha");
        assert_eq!(runners[1].status, "offline");
        assert!(
            requests[0].starts_with("GET /repos/acme/app/actions/runners?per_page=100&page=1 ")
        );
        assert!(
            requests[1].starts_with("GET /repos/acme/app/actions/runners?per_page=100&page=2 ")
        );
    }

    #[test]
    fn finds_a_runner_by_name() {
        let (base, server) = serve_once(
            "200 OK",
            r#"{"total_count":1,"runners":[{"id":7,"name":"alpha","os":"Linux","status":"online","busy":false}]}"#,
        );
        let client = Client::with_base_url(base, "secret").unwrap();
        let scope = Scope::Repository {
            owner: "acme".to_owned(),
            name: "app".to_owned(),
        };

        let found = client.runner_named(&scope, "alpha").unwrap();
        let requests = server.join().unwrap();

        assert_eq!(found.map(|runner| runner.name), Some("alpha".to_owned()));
        assert!(requests[0].contains("name=alpha"));
    }

    #[test]
    fn returns_none_for_an_unknown_runner_name() {
        let (base, server) = serve_once("200 OK", r#"{"total_count":0,"runners":[]}"#);
        let client = Client::with_base_url(base, "secret").unwrap();
        let scope = Scope::Organization("acme".to_owned());

        assert!(client.runner_named(&scope, "missing").unwrap().is_none());
        server.join().unwrap();
    }
}
