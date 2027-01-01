//! The half of a connector that holds the credential: one `EstateClient` per estate,
//! over HTTP.
//!
//! This is behind the `live` feature and is off by default, so the crate the plan engine
//! depends on opens no socket and pulls in no HTTP stack. It exists for two jobs: the
//! live test that turns a connector from "coming soon" into "available", and the local
//! mock run for AWS.
//!
//! Nothing here is the product's runner. The customer-side executor is the off switch
//! thread's, and it will hold credentials its own way. This is the smallest client that
//! can prove a connector against a real account.
//!
//! No credential is ever logged, and none is ever put in an outcome: the connectors only
//! ever see a status code and the estate's own error text.

use crate::connector::{EstateClient, EstateRequest, EstateResponse, Unreachable};
use crate::jwt;
use crate::step::Reason;
use serde::Deserialize;
use serde_json::Value;
use std::time::{SystemTime, UNIX_EPOCH};

/// The settings file. Every field is named in `switch-connectors.example.toml`, which is
/// the only copy that belongs in git: a filled-in file holds secrets and stays out.
#[derive(Debug, Clone, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub okta: Option<OktaSettings>,
    #[serde(default)]
    pub entra: Option<EntraSettings>,
    #[serde(default)]
    pub aws: Option<AwsSettings>,
    #[serde(default)]
    pub github: Option<GithubSettings>,
    #[serde(default)]
    pub slack: Option<SlackSettings>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct OktaSettings {
    /// `https://dev-123456.okta.com`, with no trailing slash.
    pub org_url: String,
    /// An API token. Okta recommends an OAuth service application with
    /// `private_key_jwt` for anything that lives longer than a test, because an API token
    /// carries whichever privileges the admin who made it has and is not scoped.
    pub api_token: String,
    /// The test application the live test deactivates and activates again. It must be an
    /// application that exists only for this test.
    pub test_app_id: String,
    /// The test user the live test suspends and unsuspends.
    pub test_user_id: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EntraSettings {
    pub tenant_id: String,
    pub client_id: String,
    pub client_secret: String,
    /// The test service principal the live test disables and enables again. Its object
    /// id, not its application id, and it must exist only for this test.
    pub test_service_principal_id: String,
    /// `https://graph.microsoft.com/v1.0` unless a sovereign cloud says otherwise.
    #[serde(default = "default_graph_base")]
    pub graph_base_url: String,
    #[serde(default = "default_login_base")]
    pub login_base_url: String,
}

fn default_graph_base() -> String {
    "https://graph.microsoft.com/v1.0".into()
}
fn default_login_base() -> String {
    "https://login.microsoftonline.com".into()
}

#[derive(Debug, Clone, Deserialize)]
pub struct AwsSettings {
    pub access_key_id: String,
    pub secret_access_key: String,
    #[serde(default)]
    pub session_token: Option<String>,
    pub account_id: String,
    #[serde(default = "default_region")]
    pub region: String,
    /// The test role the live test denies and allows again. It must be a role that
    /// exists only for this test and that nothing real assumes.
    pub test_role_name: String,
    /// An IAM user and one of its access keys, both existing only for this test. Given
    /// together they exercise the one read-back AWS really does publish: a key that reads
    /// back inactive. Leave them out and that part of the test says it was not run.
    #[serde(default)]
    pub test_user_name: Option<String>,
    #[serde(default)]
    pub test_access_key_id: Option<String>,
    /// Set to a local address such as `http://127.0.0.1:5000` to run against a mock. A
    /// mock proves our code and not the API, which is why a mock run does not make this
    /// connector available.
    #[serde(default)]
    pub endpoint_url: Option<String>,
}

fn default_region() -> String {
    "us-east-1".into()
}

#[derive(Debug, Clone, Deserialize)]
pub struct GithubSettings {
    /// `https://api.github.com`, or `https://HOST/api/v3` for GitHub Enterprise Server.
    /// Enterprise Server puts the API under a path, which is why this is a whole base and
    /// not a host.
    #[serde(default = "default_github_api_base")]
    pub api_base: String,
    /// The numeric app id, from the app's settings page. Used as the JWT issuer where the
    /// app has no client id, which is every app created before GitHub started showing one.
    pub app_id: String,
    /// The app's client id, `Iv1.` or `Iv23` followed by hex. GitHub recommends it over
    /// the numeric id and accepts either, so it is preferred here where the customer has
    /// one.
    #[serde(default)]
    pub client_id: Option<String>,
    /// Where the `.pem` GitHub generated sits on disk. A path and not the key itself,
    /// because a key in a settings file is a key in whatever backs that file up, and
    /// because nothing then has to carry it through a terminal or a message.
    pub private_key_path: String,
    /// The installation the live test suspends and unsuspends. It must be an installation
    /// that exists only for this test.
    pub test_installation_id: String,
    /// An installation access token this runner minted and still holds. Only
    /// `DELETE /installation/token` takes it, because that endpoint is authenticated with
    /// the very token it revokes and accepts nothing else. Leave it out and the part of
    /// the live test that revokes a token reports that it was not run.
    #[serde(default)]
    pub installation_token: Option<String>,
}

fn default_github_api_base() -> String {
    "https://api.github.com".into()
}

#[derive(Debug, Clone, Deserialize)]
pub struct SlackSettings {
    /// Scheme and host only. The connector emits the whole path including `/api`, so this
    /// overrides the host and nothing else.
    #[serde(default = "default_slack_api_base")]
    pub api_base: String,
    /// The agent app's own bot token, `xoxb-`. Revoking it and testing it need no scope.
    pub bot_token: String,
    /// An Enterprise Grid org administrator's user token, `xoxp-`, for the four admin
    /// methods. Leave it out on a workspace that is not on Grid and the admin part of the
    /// live test reports that it was not run.
    #[serde(default)]
    pub admin_token: Option<String>,
    /// The app's client id, for `apps.uninstall`. Slack wants it in the body rather than
    /// in a bearer header, so it is a credential like the others and is named like one.
    #[serde(default)]
    pub client_id: Option<String>,
    /// The app's client secret, for `apps.uninstall`.
    #[serde(default)]
    pub client_secret: Option<String>,
    /// The token `apps.uninstall` sends in its body. It must be a token of the
    /// installation being uninstalled and must belong to the same app as the client id and
    /// secret above, so it defaults to `bot_token`, which is exactly that. Set it only
    /// where the installation's token is not the one this runner uses for everything else.
    #[serde(default)]
    pub uninstall_token: Option<String>,
    /// The app whose installation the live test reads back. Slack's restricted-apps list
    /// takes no app id, so the probe pages the list looking for this one.
    #[serde(default)]
    pub test_app_id: Option<String>,
    /// The workspace the admin methods are scoped to.
    #[serde(default)]
    pub test_team_id: Option<String>,
}

fn default_slack_api_base() -> String {
    "https://slack.com".into()
}

impl Settings {
    pub fn from_file(path: &std::path::Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// The path in `PROVANEO_SWITCH_SETTINGS`, or nothing. The live tests skip
    /// themselves rather than fail when there is no settings file, because a developer
    /// with no accounts must still be able to run the whole suite.
    pub fn from_environment() -> Option<Result<Self, String>> {
        let path = std::env::var("PROVANEO_SWITCH_SETTINGS").ok()?;
        Some(Settings::from_file(std::path::Path::new(&path)))
    }
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// `YYYYMMDDTHHMMSSZ`, which is the only date format a signature accepts.
fn amz_date(unix: u64) -> String {
    let days = (unix / 86_400) as i64;
    let seconds = unix % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}{month:02}{day:02}T{:02}{:02}{:02}Z",
        seconds / 3_600,
        (seconds % 3_600) / 60,
        seconds % 60
    )
}

/// Howard Hinnant's civil-from-days.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn query_string(request: &EstateRequest) -> String {
    if request.query.is_empty() {
        return String::new();
    }
    let pairs: Vec<String> = request
        .query
        .iter()
        .map(|(key, value)| {
            let value = match value {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            format!(
                "{}={}",
                crate::sigv4::encode(key, false),
                crate::sigv4::encode(&value, false)
            )
        })
        .collect();
    format!("?{}", pairs.join("&"))
}

/// How the answer's text is to be read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Answers {
    Json,
    /// AWS's query protocol: XML, with lists written as repeated `<member>` elements.
    /// IAM has no JSON mode, so this is not a preference.
    AwsQuery,
}

///
/// This is the one place a real bug has already been caught, so each rule is written out.
///
/// `Retry-After` is already a duration in seconds, so it is multiplied by a thousand and
/// nothing else is done to it. `x-ratelimit-reset` is a UTC epoch second, an instant and
/// not a duration, so now is subtracted from it first and the result is clamped at zero;
/// treating that instant as a duration asks for a wait of roughly fifty-seven years, and a
/// reset that has already passed means no wait at all rather than a negative one.
///
/// `Retry-After` wins where both are present, because GitHub sends it on the secondary
/// rate limit, which is the limit a retry can actually clear.
///
/// The reset is read only on a non-2xx answer whose `x-ratelimit-remaining` is zero, and
/// that condition is load-bearing rather than cautious. GitHub puts rate-limit headers on
/// every answer including a plain permission refusal, and the GitHub connector reads a wait
/// on a 403 as proof that the 403 was a rate limit. Setting the wait from a reset that
/// arrived beside four thousand remaining requests would turn every permission refusal into
/// a rate limit. Conversely a primary rate limit arrives as a non-2xx with no `Retry-After`
/// and often an empty body, and without this rule nothing would tell it apart from a
/// permission refusal, which is the whole reason the connector depends on the wait.
///
/// Slack sends none of the three reset headers, so for Slack this reduces to the
/// `Retry-After` read and nothing more, which is what Slack's own rule asks for.
fn wait_ms(
    retry_after: Option<&str>,
    remaining: Option<&str>,
    reset: Option<&str>,
    status: u16,
    now: u64,
) -> Option<u64> {
    if let Some(seconds) = retry_after.and_then(|v| v.trim().parse::<u64>().ok()) {
        return Some(seconds.saturating_mul(1000));
    }
    if (200..300).contains(&status) {
        return None;
    }
    if remaining.map(str::trim) != Some("0") {
        return None;
    }
    let reset = reset.and_then(|v| v.trim().parse::<u64>().ok())?;
    Some(reset.saturating_sub(now).saturating_mul(1000))
}

fn header<'a>(headers: &'a ureq::http::HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

fn read_body(
    response: ureq::http::Response<ureq::Body>,
    answers: Answers,
) -> Result<EstateResponse, Unreachable> {
    let status = response.status().as_u16();
    let retry_after_ms = wait_ms(
        header(response.headers(), "retry-after"),
        header(response.headers(), "x-ratelimit-remaining"),
        header(response.headers(), "x-ratelimit-reset"),
        status,
        now_unix(),
    );
    // An answer that cannot be read is not an empty answer, and the difference matters.
    // `unwrap_or_default` used to turn a failed read into an empty string, which the
    // readers below turn into `Null`, which a probe then reports as "the answer did not
    // carry what I wanted". That sentence sends a reader to look at the estate for a fault
    // that is on this side of the wire. Found against a real AWS account on 27 December
    // 2026, where every 200 came back with a body of `null` and nothing said why.
    let text = match response.into_body().read_to_string() {
        Ok(text) => text,
        Err(error) => {
            return Err(Unreachable::new(format!(
                "the estate answered {status} and the answer's body could not be read: {error}"
            )))
        }
    };
    let body = match answers {
        Answers::Json => serde_json::from_str(&text).unwrap_or(Value::Null),
        Answers::AwsQuery => crate::awsquery::read(&text),
    };
    // Every IAM answer carries XML. One that reads as nothing is an answer this client did
    // not understand, and saying so with the first of it quoted is worth more to whoever
    // reads the line than a silent `null` ever was.
    if matches!(answers, Answers::AwsQuery) && body.is_null() && (200..300).contains(&status) {
        return Err(Unreachable::new(format!(
            "the estate answered {status} and this client could not read the answer. It began: {}",
            first_of(&text, 300)
        )));
    }
    Ok(EstateResponse {
        status,
        body,
        retry_after_ms,
    })
}

/// The first of a body, for a message that has to say what was unreadable without
/// pasting a whole answer into a log.
fn first_of(text: &str, most: usize) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return "nothing at all, the body was empty".into();
    }
    let cut: String = trimmed.chars().take(most).collect();
    if trimmed.chars().count() > most {
        format!("{cut}...")
    } else {
        cut
    }
}

/// An error from the HTTP layer is turned into an answer where the estate gave one, and
/// into `Unreachable` only where there was no answer at all. The difference is the whole
/// reason `Unreachable` exists.
fn send(
    builder: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
    answers: Answers,
) -> Result<EstateResponse, Unreachable> {
    match builder {
        Ok(response) => read_body(response, answers),
        Err(ureq::Error::StatusCode(status)) => Ok(EstateResponse {
            status,
            body: Value::Null,
            retry_after_ms: None,
        }),
        Err(error) => Err(Unreachable::new(error.to_string())),
    }
}

/// One place where a request is actually sent, so that every estate's client builds the
/// same shape and only the address, the headers and the body differ.
fn run(
    agent: &ureq::Agent,
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<String>,
    answers: Answers,
) -> Result<EstateResponse, Unreachable> {
    let mut builder = ureq::http::Request::builder().method(method).uri(url);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let request = builder
        .body(body.unwrap_or_default())
        .map_err(|e| Unreachable::new(format!("building the request: {e}")))?;
    send(agent.run(request), answers)
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into()
}

pub struct OktaClient {
    agent: ureq::Agent,
    org_url: String,
    authorization: String,
}

impl OktaClient {
    pub fn new(settings: &OktaSettings) -> Self {
        OktaClient {
            agent: agent(),
            org_url: settings.org_url.trim_end_matches('/').to_string(),
            authorization: format!("SSWS {}", settings.api_token),
        }
    }
}

impl EstateClient for OktaClient {
    fn call(&self, request: &EstateRequest) -> Result<EstateResponse, Unreachable> {
        let url = format!("{}{}{}", self.org_url, request.path, query_string(request));
        let mut headers = vec![
            ("authorization", self.authorization.as_str()),
            ("accept", "application/json"),
        ];
        let body = match &request.body {
            Some(body) => {
                headers.push(("content-type", "application/json"));
                Some(serde_json::to_string(body).map_err(|e| Unreachable::new(e.to_string()))?)
            }
            None => None,
        };
        run(
            &self.agent,
            &request.method,
            &url,
            &headers,
            body,
            Answers::Json,
        )
    }
}

pub struct EntraClient {
    agent: ureq::Agent,
    graph_base_url: String,
    bearer: String,
}

impl EntraClient {
    /// Fetches an application token with the client credentials flow. The secret is read
    /// once here and never leaves this struct.
    pub fn new(settings: &EntraSettings) -> Result<Self, String> {
        let agent = agent();
        let url = format!(
            "{}/{}/oauth2/v2.0/token",
            settings.login_base_url.trim_end_matches('/'),
            settings.tenant_id
        );
        let form = format!(
            "grant_type=client_credentials&client_id={}&client_secret={}&scope={}",
            crate::sigv4::encode(&settings.client_id, false),
            crate::sigv4::encode(&settings.client_secret, false),
            crate::sigv4::encode("https://graph.microsoft.com/.default", false)
        );
        let response = agent
            .post(&url)
            .header("content-type", "application/x-www-form-urlencoded")
            .send(form)
            .map_err(|e| format!("asking Entra for a token: {e}"))?;
        let status = response.status().as_u16();
        let body = read_body(response, Answers::Json)
            .map_err(|e| format!("reading Entra's token answer: {}", e.message))?
            .body;
        if !(200..300).contains(&status) {
            // The error code, never the body whole, because a token response can echo
            // parts of the request.
            let code = body
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            return Err(format!("Entra refused the token request: {status} {code}"));
        }
        let token = body
            .get("access_token")
            .and_then(Value::as_str)
            .ok_or("Entra's token response carried no access_token")?;
        Ok(EntraClient {
            agent,
            graph_base_url: settings.graph_base_url.trim_end_matches('/').to_string(),
            bearer: format!("Bearer {token}"),
        })
    }
}

impl EstateClient for EntraClient {
    fn call(&self, request: &EstateRequest) -> Result<EstateResponse, Unreachable> {
        let url = format!(
            "{}{}{}",
            self.graph_base_url,
            request.path,
            query_string(request)
        );
        let mut headers = vec![
            ("authorization", self.bearer.as_str()),
            ("accept", "application/json"),
        ];
        let body = match &request.body {
            Some(body) => {
                headers.push(("content-type", "application/json"));
                Some(serde_json::to_string(body).map_err(|e| Unreachable::new(e.to_string()))?)
            }
            None => None,
        };
        run(
            &self.agent,
            &request.method,
            &url,
            &headers,
            body,
            Answers::Json,
        )
    }
}

/// AWS, for both IAM and Roles Anywhere.
///
/// The first segment of the connector's path names the AWS service, which this client
/// strips and uses to pick the host and the signing service. IAM's body arrives as a map
/// of query-protocol arguments and is form-encoded here, with the API version added;
/// Roles Anywhere is REST and its body, when there is one, is JSON.
pub struct AwsClient {
    agent: ureq::Agent,
    credentials: crate::sigv4::Credentials,
    region: String,
    endpoint_url: Option<String>,
}

impl AwsClient {
    pub fn new(settings: &AwsSettings) -> Self {
        AwsClient {
            agent: agent(),
            credentials: crate::sigv4::Credentials {
                access_key_id: settings.access_key_id.clone(),
                secret_access_key: settings.secret_access_key.clone(),
                session_token: settings.session_token.clone(),
            },
            region: settings.region.clone(),
            endpoint_url: settings
                .endpoint_url
                .as_ref()
                .map(|url| url.trim_end_matches('/').to_string()),
        }
    }

    fn route(&self, path: &str) -> Result<(String, String, String), Unreachable> {
        let trimmed = path.trim_start_matches('/');
        let (service, rest) = trimmed.split_once('/').unwrap_or((trimmed, ""));
        let (aws_service, host) = match service {
            // IAM is global and signed in us-east-1 whatever region the runner is in.
            "iam" => ("iam", "iam.amazonaws.com".to_string()),
            "rolesanywhere" => (
                "rolesanywhere",
                format!("rolesanywhere.{}.amazonaws.com", self.region),
            ),
            other => {
                return Err(Unreachable::new(format!(
                    "the path named the AWS service {other}, which this client does not serve"
                )))
            }
        };
        Ok((aws_service.to_string(), host, format!("/{rest}")))
    }
}

impl EstateClient for AwsClient {
    fn call(&self, request: &EstateRequest) -> Result<EstateResponse, Unreachable> {
        let (aws_service, host, path) = self.route(&request.path)?;
        let signing_region = if aws_service == "iam" {
            "us-east-1".to_string()
        } else {
            self.region.clone()
        };

        let (body, content_type) = if aws_service == "iam" {
            let mut pairs = vec![("Version".to_string(), "2010-05-08".to_string())];
            if let Some(arguments) = request.body.as_ref().and_then(Value::as_object) {
                for (key, value) in arguments {
                    let value = match value {
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    };
                    pairs.push((key.clone(), value));
                }
            }
            let encoded = pairs
                .iter()
                .map(|(k, v)| {
                    format!(
                        "{}={}",
                        crate::sigv4::encode(k, false),
                        crate::sigv4::encode(v, false)
                    )
                })
                .collect::<Vec<_>>()
                .join("&");
            (encoded, "application/x-www-form-urlencoded")
        } else {
            let body = request
                .body
                .as_ref()
                .map(|b| serde_json::to_string(b).unwrap_or_default())
                .unwrap_or_default();
            (body, "application/json")
        };

        let accept = if aws_service == "iam" {
            "text/xml"
        } else {
            "application/json"
        };

        let amz_date = amz_date(now_unix());
        let signed = crate::sigv4::sign(
            &self.credentials,
            &request.method,
            &host,
            &path,
            &[],
            body.as_bytes(),
            &signing_region,
            &aws_service,
            &amz_date,
        );

        let base = self
            .endpoint_url
            .clone()
            .unwrap_or_else(|| format!("https://{host}"));
        let url = format!("{base}{path}{}", query_string(request));

        let mut headers = vec![
            // The host is signed, so it is sent even when the request goes to a local
            // address: a signature over one host presented with another is refused.
            ("host", host.as_str()),
            ("x-amz-date", signed.amz_date.as_str()),
            ("x-amz-content-sha256", signed.content_sha256.as_str()),
            ("authorization", signed.authorization.as_str()),
            ("content-type", content_type),
            // Ask for what each service's reader can read, and never for what is merely
            // convenient. IAM is query protocol and answers XML by default, but it DOES
            // honour `accept: application/json` and answer JSON, with the envelope left on
            // and lists still wrapped in `member`. Asking every service for JSON meant real
            // IAM answered in a shape the XML reader could not read, while the mock ignored
            // the header and answered XML, so the fault was invisible until 27 December
            // 2026 and a real account. The comment this replaces said IAM has no JSON mode.
            // It has one. We do not want it.
            ("accept", accept),
        ];
        if let Some(token) = &signed.session_token {
            headers.push(("x-amz-security-token", token.as_str()));
        }
        // Roles Anywhere is REST and answers JSON. IAM is query protocol and is asked for
        // the XML its reader is written for.
        let answers = if aws_service == "iam" {
            Answers::AwsQuery
        } else {
            Answers::Json
        };
        run(
            &self.agent,
            &request.method,
            &url,
            &headers,
            Some(body),
            answers,
        )
    }
}

/// The runner holds no credential by the name the connector asked for. Reported as
/// `no_credential` and never as an outage, so that nobody reads a filled-in settings file
/// and a reported outage side by side and goes looking at the estate.
fn missing_credential(estate: &str, name: &str) -> Unreachable {
    Unreachable {
        message: format!(
            "configuration, not an outage: the {estate} connector asked for the credential named \
             {name} and this client holds no such credential. Fill it in in the settings file. The \
             estate was not called, so nothing was withdrawn and nothing was read back."
        ),
        reason: Reason::NoCredential,
    }
}

/// GitHub, for an app acting on its own installations.
///
/// The app's private key never leaves this struct and the JWT minted from it is built per
/// call and dropped with the call. Neither reaches a log, an outcome or an `Unreachable`
/// message.
pub struct GithubClient {
    agent: ureq::Agent,
    api_base: String,
    /// The app's client id where the customer has one, the numeric app id otherwise.
    /// GitHub accepts either as `iss` and recommends the client id.
    issuer: String,
    private_key_pem: String,
    installation_token: Option<String>,
    /// A plain product user agent. GitHub answers 403 to a request without one, so it is
    /// not optional, and nothing about the machine or the person goes in it.
    user_agent: String,
}

impl std::fmt::Debug for GithubClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GithubClient")
            .field("api_base", &self.api_base)
            .field("issuer", &self.issuer)
            .finish_non_exhaustive()
    }
}

/// The product's own user agent, with nothing in it that identifies a machine or a person.
const USER_AGENT: &str = "provaneo-recorder-switch/0.1";

/// Pinned rather than omitted. An unpinned request gets whatever version is current, and a
/// connector whose behaviour changes under it without a release has fixtures that have
/// stopped meaning anything.
const GITHUB_API_VERSION: &str = "2022-11-28";

impl GithubClient {
    /// Reads the key off disk and checks that it parses, here rather than at the first
    /// call, because a key that is neither PKCS#1 nor PKCS#8 is a configuration fault and
    /// must not be reported as the estate failing to answer.
    pub fn new(settings: &GithubSettings) -> Result<Self, String> {
        let pem = std::fs::read_to_string(&settings.private_key_path)
            .map_err(|e| format!("{}: {e}", settings.private_key_path))?;
        let issuer = settings
            .client_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .unwrap_or(settings.app_id.as_str())
            .to_string();
        let client = GithubClient {
            agent: agent(),
            api_base: settings.api_base.trim_end_matches('/').to_string(),
            issuer,
            private_key_pem: pem,
            installation_token: settings
                .installation_token
                .as_deref()
                .map(str::trim)
                .filter(|token| !token.is_empty())
                .map(str::to_string),
            user_agent: USER_AGENT.to_string(),
        };
        // The error names the two accepted PEM labels rather than the path, because the
        // usual cause is a key manager that handed back a certificate or a public key and
        // the file name says nothing about which.
        jwt::app_jwt(&client.private_key_pem, &client.issuer, 0)
            .map_err(|e| format!("{}: {e}", settings.private_key_path))?;
        Ok(client)
    }

    /// The `Authorization` value for whichever credential the connector named.
    ///
    /// `app` is a JWT minted from the app's own key, which is the only credential GitHub
    /// accepts on a call about an installation. `installation_token` is the token the
    /// runner holds, which `DELETE /installation/token` is authenticated with because that
    /// endpoint revokes the very token it is called with and accepts nothing else.
    fn bearer(&self, credential: Option<&str>) -> Result<String, Unreachable> {
        match credential {
            Some("app") | None => {
                let token = jwt::app_jwt(&self.private_key_pem, &self.issuer, now_unix() as i64)
                    // The key parsed at construction, so a failure here is the signature
                    // and not the file. The message carries neither the key nor a token.
                    .map_err(|e| Unreachable::new(format!("minting the app JWT: {e}")))?;
                Ok(format!("Bearer {token}"))
            }
            Some("installation_token") => match &self.installation_token {
                Some(token) => Ok(format!("Bearer {token}")),
                None => Err(missing_credential("GitHub", "installation_token")),
            },
            Some(other) => Err(missing_credential("GitHub", other)),
        }
    }
}

impl EstateClient for GithubClient {
    fn call(&self, request: &EstateRequest) -> Result<EstateResponse, Unreachable> {
        let authorization = self.bearer(request.credential.as_deref())?;
        let url = format!("{}{}{}", self.api_base, request.path, query_string(request));
        let mut headers = vec![
            ("authorization", authorization.as_str()),
            ("accept", "application/vnd.github+json"),
            ("x-github-api-version", GITHUB_API_VERSION),
            ("user-agent", self.user_agent.as_str()),
        ];
        let body = match &request.body {
            Some(body) => {
                headers.push(("content-type", "application/json"));
                Some(serde_json::to_string(body).map_err(|e| Unreachable::new(e.to_string()))?)
            }
            None => None,
        };
        run(
            &self.agent,
            &request.method,
            &url,
            &headers,
            body,
            Answers::Json,
        )
    }
}

/// The three fields `apps.uninstall` takes, form-encoded.
///
/// Slack requires all three together and all three are credentials, so the connector sends
/// no body at all and names the credential `app_client`. Sending the token alone gets HTTP
/// 200 with `{"ok": false, "error": "bad_client_secret"}`, which the connector reports
/// faithfully as `invalid_request` and which reads as a connector defect when it is a
/// client one. All three must come from the same app.
fn uninstall_form(token: &str, client_id: &str, client_secret: &str) -> String {
    format!(
        "token={}&client_id={}&client_secret={}",
        crate::sigv4::encode(token, false),
        crate::sigv4::encode(client_id, false),
        crate::sigv4::encode(client_secret, false)
    )
}

/// Slack, for the bot token, the org administrator's token and the app's client identity.
pub struct SlackClient {
    agent: ureq::Agent,
    api_base: String,
    bot_token: String,
    admin_token: Option<String>,
    client_id: Option<String>,
    client_secret: Option<String>,
    uninstall_token: String,
}

impl std::fmt::Debug for SlackClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SlackClient")
            .field("api_base", &self.api_base)
            .finish_non_exhaustive()
    }
}

impl SlackClient {
    pub fn new(settings: &SlackSettings) -> Self {
        let some = |value: &Option<String>| {
            value
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
        };
        SlackClient {
            agent: agent(),
            api_base: settings.api_base.trim_end_matches('/').to_string(),
            bot_token: settings.bot_token.trim().to_string(),
            admin_token: some(&settings.admin_token),
            client_id: some(&settings.client_id),
            client_secret: some(&settings.client_secret),
            // A token of the installation being uninstalled, which is what the bot token
            // is, so it stands in unless the settings name another.
            uninstall_token: some(&settings.uninstall_token)
                .unwrap_or_else(|| settings.bot_token.trim().to_string()),
        }
    }

    /// The bearer token for a named credential, for every method but `apps.uninstall`.
    fn bearer(&self, credential: Option<&str>) -> Result<String, Unreachable> {
        let token = match credential {
            Some("bot") | None => Some(self.bot_token.as_str()),
            Some("admin") => self.admin_token.as_deref(),
            Some(other) => return Err(missing_credential("Slack", other)),
        };
        match token.filter(|t| !t.is_empty()) {
            Some(token) => Ok(format!("Bearer {token}")),
            None => Err(missing_credential("Slack", credential.unwrap_or("bot"))),
        }
    }

    /// The one method here that is not a bearer-token call, so it has its own encoding
    /// path: no `Authorization` header, and the credential in three form fields instead.
    fn uninstall(&self, request: &EstateRequest) -> Result<EstateResponse, Unreachable> {
        let (Some(client_id), Some(client_secret)) =
            (self.client_id.as_deref(), self.client_secret.as_deref())
        else {
            return Err(missing_credential("Slack", "app_client"));
        };
        if self.uninstall_token.is_empty() {
            return Err(missing_credential("Slack", "app_client"));
        }
        let body = uninstall_form(&self.uninstall_token, client_id, client_secret);
        let url = format!("{}{}{}", self.api_base, request.path, query_string(request));
        run(
            &self.agent,
            &request.method,
            &url,
            &[
                ("content-type", "application/x-www-form-urlencoded"),
                ("accept", "application/json"),
            ],
            Some(body),
            Answers::Json,
        )
        .and_then(answered_in_json)
    }
}

/// A 2xx whose body is not JSON did not come from Slack.
///
/// Slack puts a JSON object on every method's answer, so anything else on a success status
/// is something between the runner and Slack answering instead of Slack, which is the
/// estate not answering rather than refusing. Handing the connector a null body would have
/// it read `ok` off nothing and report a refusal Slack never made.
///
/// Only a 2xx is checked. A non-2xx goes through `classify` in the connector before the
/// body is read at all, so a 429 with an empty body and a `Retry-After` header stays the
/// rate limit it is rather than becoming an outage.
fn answered_in_json(response: EstateResponse) -> Result<EstateResponse, Unreachable> {
    if (200..300).contains(&response.status) && response.body.is_null() {
        return Err(Unreachable::new(format!(
            "Slack answered HTTP {} with a body that is not JSON, so something between the \
             runner and Slack answered instead of Slack",
            response.status
        )));
    }
    Ok(response)
}

impl EstateClient for SlackClient {
    fn call(&self, request: &EstateRequest) -> Result<EstateResponse, Unreachable> {
        if request.credential.as_deref() == Some("app_client") {
            return self.uninstall(request);
        }
        let authorization = self.bearer(request.credential.as_deref())?;
        let url = format!("{}{}{}", self.api_base, request.path, query_string(request));
        let mut headers = vec![
            ("authorization", authorization.as_str()),
            ("accept", "application/json"),
        ];
        let body = match &request.body {
            Some(body) => {
                headers.push(("content-type", "application/json; charset=utf-8"));
                Some(serde_json::to_string(body).map_err(|e| Unreachable::new(e.to_string()))?)
            }
            // `auth.revoke` and `auth.test` carry no body at all, and Slack wants no
            // content type on a request that has none.
            None => None,
        };
        run(
            &self.agent,
            &request.method,
            &url,
            &headers,
            body,
            Answers::Json,
        )
        .and_then(answered_in_json)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_the_date_a_signature_needs() {
        assert_eq!(amz_date(0), "19700101T000000Z");
        // 2026-12-25T06:11:04Z
        assert_eq!(amz_date(1_798_179_064), "20261225T061104Z");
    }

    #[test]
    fn names_the_aws_service_from_the_first_path_segment() {
        let client = AwsClient::new(&AwsSettings {
            access_key_id: "AKIDEXAMPLE".into(),
            secret_access_key: "secret".into(),
            session_token: None,
            account_id: "111122223333".into(),
            region: "ap-south-1".into(),
            test_role_name: "test".into(),
            test_user_name: None,
            test_access_key_id: None,
            endpoint_url: None,
        });
        let (service, host, path) = client.route("/iam/").expect("iam routes");
        assert_eq!(
            (service.as_str(), host.as_str(), path.as_str()),
            ("iam", "iam.amazonaws.com", "/")
        );
        let (service, host, path) = client
            .route("/rolesanywhere/profile/abc/disable")
            .expect("roles anywhere routes");
        assert_eq!(service, "rolesanywhere");
        assert_eq!(host, "rolesanywhere.ap-south-1.amazonaws.com");
        assert_eq!(path, "/profile/abc/disable");
        assert!(client.route("/s3/bucket").is_err());
    }
}

#[cfg(test)]
mod github_and_slack_tests {
    use super::*;
    use rsa::pkcs1::EncodeRsaPrivateKey;
    use rsa::RsaPrivateKey;

    /// 2026-12-25T06:11:04Z, used as a fixed now so the arithmetic below reads as
    /// arithmetic rather than as whatever the clock said.
    const NOW: u64 = 1_798_179_064;

    fn github_settings(key_path: &std::path::Path) -> GithubSettings {
        GithubSettings {
            api_base: default_github_api_base(),
            app_id: "123456".into(),
            client_id: None,
            private_key_path: key_path.display().to_string(),
            test_installation_id: "99887766".into(),
            installation_token: None,
        }
    }

    fn slack_settings() -> SlackSettings {
        SlackSettings {
            api_base: default_slack_api_base(),
            bot_token: "xoxb-not-a-real-token".into(),
            admin_token: None,
            client_id: None,
            client_secret: None,
            uninstall_token: None,
            test_app_id: None,
            test_team_id: None,
        }
    }

    /// 1024 bits is below what GitHub issues and is used here only because these tests
    /// generate a key on every run and the arithmetic is the slow part.
    fn write_a_key(directory: &std::path::Path) -> std::path::PathBuf {
        let key = RsaPrivateKey::new(&mut rand::thread_rng(), 1024).expect("a key");
        let pem = key.to_pkcs1_pem(rsa::pkcs1::LineEnding::LF).expect("pkcs1");
        let path = directory.join("live-test-key.pem");
        std::fs::write(&path, pem.as_bytes()).expect("written");
        path
    }

    fn a_directory(name: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("recorder-switch-live-{name}"));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("a directory");
        path
    }

    #[test]
    fn retry_after_is_already_a_duration_in_seconds() {
        assert_eq!(wait_ms(Some("30"), None, None, 429, NOW), Some(30_000));
        assert_eq!(wait_ms(Some(" 1 "), None, None, 403, NOW), Some(1_000));
    }

    #[test]
    fn the_rate_limit_reset_is_an_instant_and_is_read_as_one() {
        // Ninety seconds from now, which is a wait of ninety seconds and not of the fifty
        // seven years the epoch second itself would ask for.
        let reset = (NOW + 90).to_string();
        assert_eq!(
            wait_ms(None, Some("0"), Some(&reset), 403, NOW),
            Some(90_000)
        );
    }

    #[test]
    fn a_reset_already_in_the_past_is_no_wait_at_all() {
        let reset = (NOW - 600).to_string();
        assert_eq!(wait_ms(None, Some("0"), Some(&reset), 403, NOW), Some(0));
    }

    #[test]
    fn retry_after_wins_where_both_are_present() {
        // The secondary limit is the one a retry clears, and it is the one GitHub sends
        // Retry-After on.
        let reset = (NOW + 3_600).to_string();
        assert_eq!(
            wait_ms(Some("60"), Some("0"), Some(&reset), 429, NOW),
            Some(60_000)
        );
    }

    #[test]
    fn a_primary_limit_with_no_retry_after_is_still_a_wait() {
        // The third signal: an empty-bodied non-2xx with nothing remaining, which the
        // connector reads as a rate limit rather than as a permission refusal.
        let reset = (NOW + 1_200).to_string();
        assert_eq!(
            wait_ms(None, Some("0"), Some(&reset), 403, NOW),
            Some(1_200_000)
        );
    }

    #[test]
    fn a_refusal_with_requests_remaining_carries_no_wait() {
        // GitHub puts rate-limit headers on a plain permission refusal too, and a wait
        // read from one would turn every 403 into a rate limit.
        let reset = (NOW + 1_200).to_string();
        assert_eq!(wait_ms(None, Some("4999"), Some(&reset), 403, NOW), None);
        assert_eq!(wait_ms(None, None, Some(&reset), 403, NOW), None);
    }

    #[test]
    fn a_successful_call_that_exhausted_the_window_is_still_a_success() {
        let reset = (NOW + 1_200).to_string();
        assert_eq!(wait_ms(None, Some("0"), Some(&reset), 200, NOW), None);
    }

    #[test]
    fn the_github_host_defaults_and_trims_and_takes_an_enterprise_base() {
        let directory = a_directory("github-host");
        let key = write_a_key(&directory);
        let client = GithubClient::new(&github_settings(&key)).expect("a client");
        assert_eq!(client.api_base, "https://api.github.com");

        let mut settings = github_settings(&key);
        settings.api_base = "https://github.example.com/api/v3/".into();
        let client = GithubClient::new(&settings).expect("a client");
        assert_eq!(client.api_base, "https://github.example.com/api/v3");
    }

    #[test]
    fn the_issuer_is_the_client_id_where_there_is_one() {
        let directory = a_directory("github-issuer");
        let key = write_a_key(&directory);
        let client = GithubClient::new(&github_settings(&key)).expect("a client");
        assert_eq!(client.issuer, "123456");

        let mut settings = github_settings(&key);
        settings.client_id = Some("Iv23liAbCdEf".into());
        let client = GithubClient::new(&settings).expect("a client");
        assert_eq!(client.issuer, "Iv23liAbCdEf");

        // An empty field in a template that was never filled in is not a client id.
        settings.client_id = Some("  ".into());
        let client = GithubClient::new(&settings).expect("a client");
        assert_eq!(client.issuer, "123456");
    }

    #[test]
    fn a_key_that_parses_as_neither_pem_is_a_configuration_fault() {
        let directory = a_directory("github-bad-key");
        let path = directory.join("not-a-key.pem");
        std::fs::write(
            &path,
            b"-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n",
        )
        .expect("written");
        let error = GithubClient::new(&github_settings(&path)).expect_err("refused");
        assert!(
            error.contains("PKCS#1") && error.contains("PKCS#8"),
            "the error names both accepted labels: {error}"
        );
    }

    #[test]
    fn a_credential_this_client_does_not_hold_is_named_and_is_not_an_outage() {
        let directory = a_directory("github-missing");
        let key = write_a_key(&directory);
        let client = GithubClient::new(&github_settings(&key)).expect("a client");
        let error = client
            .bearer(Some("installation_token"))
            .expect_err("no such credential");
        assert_eq!(
            error.reason,
            Reason::NoCredential,
            "a credential nobody filled in is configuration, not an outage"
        );
        assert!(
            error.message.contains("installation_token"),
            "{}",
            error.message
        );
        assert!(
            error.message.contains("configuration, not an outage"),
            "{}",
            error.message
        );

        let slack = SlackClient::new(&slack_settings());
        let error = slack.bearer(Some("admin")).expect_err("no such credential");
        assert_eq!(error.reason, Reason::NoCredential);
        assert!(error.message.contains("admin"), "{}", error.message);
        assert!(
            error.message.contains("configuration, not an outage"),
            "{}",
            error.message
        );
    }

    #[test]
    fn the_installation_token_is_sent_only_where_the_connector_asked_for_it() {
        let directory = a_directory("github-token");
        let key = write_a_key(&directory);
        let mut settings = github_settings(&key);
        settings.installation_token = Some("ghs-not-a-real-token".into());
        let client = GithubClient::new(&settings).expect("a client");
        assert_eq!(
            client
                .bearer(Some("installation_token"))
                .expect("held")
                .as_str(),
            "Bearer ghs-not-a-real-token"
        );
        // The app credential is a JWT whatever else the client holds: the token would be
        // accepted by nothing on the three installation paths.
        let app = client.bearer(Some("app")).expect("minted");
        assert_eq!(app.trim_start_matches("Bearer ").split('.').count(), 3);
    }

    /// Carried over from the connector that held the key before this one. The JWT must not
    /// be findable in anything the client hands back or in anything a recording holds.
    #[test]
    fn the_app_jwt_reaches_nothing_the_client_returns() {
        let directory = a_directory("github-redaction");
        let key = write_a_key(&directory);
        let client = GithubClient::new(&github_settings(&key)).expect("a client");
        let bearer = client.bearer(Some("app")).expect("minted");
        let token = bearer.trim_start_matches("Bearer ");
        assert_eq!(token.split('.').count(), 3, "an app JWT has three parts");
        assert!(
            token.starts_with("eyJ"),
            "a JWT begins with its base64url header"
        );

        // The request the connector emits travels into a recording, and the credential is
        // a name in it and never a value. This is the assertion the whole rule exists for.
        let request = EstateRequest::new("PUT", "/app/installations/99887766/suspended")
            .with_credential("app");
        let recorded = serde_json::to_string(&request).expect("json");
        assert!(!recorded.contains(token), "the JWT reached a recording");
        assert!(!recorded.contains("eyJ"), "the JWT reached a recording");

        // Nor does it reach a log through the client itself.
        let printed = format!("{client:?}");
        assert!(!printed.contains(token), "the JWT reached a log");
        assert!(!printed.contains("BEGIN"), "the private key reached a log");
        assert!(
            !printed.contains("PRIVATE"),
            "the private key reached a log"
        );

        // Nor does it reach the one error this client can return.
        let error = client
            .bearer(Some("nothing_named_this"))
            .expect_err("refused");
        assert!(!error.message.contains(token));
        assert!(!error.message.contains("eyJ"));
    }

    #[test]
    fn apps_uninstall_sends_the_three_values_slack_requires() {
        // Sending the token alone gets `bad_client_secret`, which the connector reports as
        // invalid_request and which reads as a connector defect when it is a client one.
        let form = uninstall_form("xoxb-token", "4096.1234", "a secret/with+symbols");
        assert_eq!(
            form,
            "token=xoxb-token&client_id=4096.1234&client_secret=a%20secret%2Fwith%2Bsymbols"
        );
        assert_eq!(form.matches('&').count(), 2, "three fields");
    }

    #[test]
    fn the_uninstall_token_defaults_to_the_installations_own_bot_token() {
        let client = SlackClient::new(&slack_settings());
        assert_eq!(client.uninstall_token, "xoxb-not-a-real-token");

        let mut settings = slack_settings();
        settings.uninstall_token = Some("xoxb-another-installation".into());
        let client = SlackClient::new(&settings);
        assert_eq!(client.uninstall_token, "xoxb-another-installation");
    }

    #[test]
    fn apps_uninstall_without_the_client_identity_names_what_is_missing() {
        let client = SlackClient::new(&slack_settings());
        let request =
            EstateRequest::new("POST", "/api/apps.uninstall").with_credential("app_client");
        let error = client.call(&request).expect_err("no client identity");
        assert!(error.message.contains("app_client"), "{}", error.message);
        assert!(
            error.message.contains("configuration, not an outage"),
            "{}",
            error.message
        );
    }

    #[test]
    fn the_slack_host_defaults_and_overrides_the_host_alone() {
        let client = SlackClient::new(&slack_settings());
        assert_eq!(client.api_base, "https://slack.com");

        let mut settings = slack_settings();
        settings.api_base = "https://slack.example.com/".into();
        let client = SlackClient::new(&settings);
        // The connector emits the whole path including /api, so the base is a host and the
        // path is not touched.
        assert_eq!(client.api_base, "https://slack.example.com");
    }

    #[test]
    fn a_slack_answer_that_is_not_json_is_the_estate_not_answering() {
        let not_json = EstateResponse {
            status: 200,
            body: Value::Null,
            retry_after_ms: None,
        };
        let error = answered_in_json(not_json).expect_err("unreachable");
        assert!(error.message.contains("not JSON"), "{}", error.message);

        // A rate limit with an empty body is Slack answering, and the status carries it.
        let limited = EstateResponse {
            status: 429,
            body: Value::Null,
            retry_after_ms: Some(30_000),
        };
        let response = answered_in_json(limited).expect("an answer");
        assert_eq!(response.status, 429);
        assert_eq!(response.retry_after_ms, Some(30_000));

        let answered = EstateResponse::ok(serde_json::json!({ "ok": true }));
        assert!(answered_in_json(answered).is_ok());
    }

    #[test]
    fn a_query_value_is_percent_encoded() {
        // Neither connector emits a query today. The encoding is pinned so that one that
        // starts to cannot put a raw value in a URL.
        let request = EstateRequest::new("GET", "/app/installations").with_query("a b", "c/d");
        assert_eq!(query_string(&request), "?a%20b=c%2Fd");
        assert_eq!(query_string(&EstateRequest::new("GET", "/x")), "");
    }
}
