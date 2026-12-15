// Blocking client for what an access review needs: agents, vaults, MCP
// connections and outbound share links, plus the calls that revoke them.
#![allow(dead_code)]

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

pub const DEFAULT_BASE_URL: &str = "https://api.1claw.co";

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum KeyKind {
    User,
    Agent,
}

#[derive(Clone, Debug)]
pub struct Credentials {
    pub base_url: String,
    pub kind: KeyKind,
    pub api_key: String,
}

#[derive(Deserialize, Debug, Clone)]
struct TokenResponse {
    access_token: String,
    expires_in: Option<u64>,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Agent {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub is_active: bool,
    pub scopes: Vec<String>,
    pub vault_ids: Vec<String>,
    pub created_at: String,
    pub last_active_at: Option<String>,
    pub expires_at: Option<String>,
    pub api_key_expires_at: Option<String>,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Vault {
    pub id: String,
    pub name: String,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default)]
#[serde(default)]
pub struct McpConnection {
    pub id: String,
    pub client_name: String,
    pub agent_id: Option<String>,
    pub agent_name: Option<String>,
    pub vault_id: Option<String>,
    pub vault_name: Option<String>,
    pub user_email: Option<String>,
    pub created_at: String,
    pub last_used_at: Option<String>,
    pub expires_at: Option<String>,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Share {
    pub id: String,
    pub secret_path: String,
    pub recipient_type: String,
    pub recipient_email: Option<String>,
    pub access_count: i64,
    pub max_access_count: Option<i64>,
    pub expires_at: Option<String>,
    pub created_at: String,
    pub is_expired: bool,
}

/// what a revoke did: done, or queued for someone's approval
#[derive(Debug, Clone, PartialEq)]
pub enum Revoked {
    Done,
    Queued,
}

pub struct Client {
    http: reqwest::blocking::Client,
    creds: Credentials,
    token: Option<(String, Instant)>,
}

fn http() -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent(concat!("access-review/", env!("CARGO_PKG_VERSION")))
        .build()
        .expect("http client")
}

impl Client {
    pub fn new(creds: Credentials) -> Self {
        Self { http: http(), creds, token: None }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.creds.base_url.trim_end_matches('/'), path)
    }

    pub fn login(&mut self) -> Result<(), String> {
        let endpoint = match self.creds.kind {
            KeyKind::User => "/v1/auth/api-key-token",
            KeyKind::Agent => "/v1/auth/agent-token",
        };
        let resp = self
            .http
            .post(self.url(endpoint))
            .json(&json!({ "api_key": self.creds.api_key }))
            .send()
            .map_err(|e| format!("network error: {e}"))?;
        let tok: TokenResponse = read_json(resp)?;
        let ttl = tok.expires_in.unwrap_or(900).saturating_sub(30).max(30);
        self.token = Some((tok.access_token, Instant::now() + Duration::from_secs(ttl)));
        Ok(())
    }

    fn bearer(&mut self) -> Result<String, String> {
        match &self.token {
            Some((t, exp)) if Instant::now() < *exp => Ok(t.clone()),
            _ => {
                self.login()?;
                Ok(self.token.as_ref().unwrap().0.clone())
            }
        }
    }

    fn send(&mut self, method: reqwest::Method, path: &str, body: Option<&Value>) -> Result<reqwest::blocking::Response, String> {
        for attempt in 0..2 {
            let token = self.bearer()?;
            let mut req = self.http.request(method.clone(), self.url(path)).bearer_auth(token);
            if let Some(b) = body {
                req = req.json(b);
            }
            let resp = req.send().map_err(|e| format!("network error: {e}"))?;
            if resp.status() == reqwest::StatusCode::UNAUTHORIZED && attempt == 0 {
                self.token = None;
                continue;
            }
            return Ok(resp);
        }
        unreachable!()
    }

    fn get<T: for<'de> Deserialize<'de>>(&mut self, path: &str) -> Result<T, String> {
        let r = self.send(reqwest::Method::GET, path, None)?;
        read_json(r)
    }

    pub fn agents(&mut self) -> Result<Vec<Agent>, String> {
        #[derive(Deserialize)]
        struct R {
            #[serde(default)]
            agents: Vec<Agent>,
        }
        Ok(self.get::<R>("/v1/agents")?.agents)
    }

    pub fn vaults(&mut self) -> Result<Vec<Vault>, String> {
        #[derive(Deserialize)]
        struct R {
            #[serde(default)]
            vaults: Vec<Vault>,
        }
        Ok(self.get::<R>("/v1/vaults")?.vaults)
    }

    pub fn mcp(&mut self) -> Result<Vec<McpConnection>, String> {
        #[derive(Deserialize)]
        struct R {
            #[serde(default)]
            connections: Vec<McpConnection>,
        }
        Ok(self.get::<R>("/v1/mcp/oauth/connections")?.connections)
    }

    pub fn shares(&mut self) -> Result<Vec<Share>, String> {
        #[derive(Deserialize)]
        struct R {
            #[serde(default)]
            shares: Vec<Share>,
        }
        Ok(self.get::<R>("/v1/shares/outbound")?.shares)
    }

    /// disabling, not deleting: easy to undo if the review got it wrong
    pub fn disable_agent(&mut self, id: &str) -> Result<Revoked, String> {
        let r = self.send(reqwest::Method::PATCH, &format!("/v1/agents/{}", enc(id)), Some(&json!({ "is_active": false })))?;
        if r.status() == reqwest::StatusCode::ACCEPTED {
            return Ok(Revoked::Queued);
        }
        check(r).map(|_| Revoked::Done)
    }

    pub fn disconnect_mcp(&mut self, id: &str) -> Result<Revoked, String> {
        let r = self.send(reqwest::Method::DELETE, &format!("/v1/mcp/oauth/connections/{}", enc(id)), None)?;
        check(r).map(|_| Revoked::Done)
    }

    pub fn revoke_share(&mut self, id: &str) -> Result<Revoked, String> {
        let r = self.send(reqwest::Method::DELETE, &format!("/v1/share/{}", enc(id)), None)?;
        if r.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(Revoked::Done);
        }
        check(r).map(|_| Revoked::Done)
    }
}

fn enc(s: &str) -> String {
    urlencoding::encode(s).into_owned()
}

fn enc_path(p: &str) -> String {
    p.split('/').map(enc).collect::<Vec<_>>().join("/")
}

fn check(resp: reqwest::blocking::Response) -> Result<reqwest::blocking::Response, String> {
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let text = resp.text().unwrap_or_default();
    let msg = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| {
            ["detail", "title", "error", "message"]
                .iter()
                .find_map(|k| v.get(*k).and_then(|m| m.as_str().map(str::to_string)))
        })
        .unwrap_or_else(|| text.chars().take(200).collect());
    Err(format!("{} {}", status.as_u16(), msg).trim().to_string())
}

fn read_json<T: for<'de> Deserialize<'de>>(resp: reqwest::blocking::Response) -> Result<T, String> {
    check(resp)?.json::<T>().map_err(|e| format!("bad response: {e}"))
}
