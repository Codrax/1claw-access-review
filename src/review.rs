// Turns agents, MCP connections and share links into one list of things to
// review, with the reasons each one might not need access any more.
// Decisions are kept per review cycle in review.json (ids and notes only).

use crate::api::{Agent, McpConnection, Share, Vault};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, PartialOrd, Ord, Hash)]
pub enum Kind {
    Agent,
    Mcp,
    Share,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Agent => "agent",
            Kind::Mcp => "MCP connection",
            Kind::Share => "share link",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Sev {
    High,
    Medium,
    Low,
}

#[derive(Clone, Debug)]
pub struct Signal {
    pub sev: Sev,
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct Item {
    /// "agent:<id>", "mcp:<id>", "share:<id>"
    pub key: String,
    pub kind: Kind,
    pub id: String,
    pub name: String,
    pub detail: String,
    pub last_used: Option<String>,
    pub signals: Vec<Signal>,
    /// already gone or disabled: nothing to revoke
    pub inert: bool,
}

impl Item {
    pub fn worst(&self) -> Option<Sev> {
        self.signals.iter().map(|s| s.sev).min()
    }

    pub fn suggest(&self) -> Decision {
        match self.worst() {
            _ if self.inert => Decision::Keep,
            Some(Sev::High) => Decision::Revoke,
            _ => Decision::Keep,
        }
    }

    pub fn needs_attention(&self) -> bool {
        !self.inert && matches!(self.worst(), Some(Sev::High | Sev::Medium))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum Decision {
    #[default]
    Undecided,
    Keep,
    Revoke,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Entry {
    pub decision: Decision,
    pub note: String,
    pub at: String,
    /// set once the revoke went through (or got queued)
    pub applied: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Cycle {
    pub started: String,
    pub entries: BTreeMap<String, Entry>,
}

#[derive(Clone, Copy)]
pub struct Rules {
    pub stale_days: i64,
    pub quiet_days: i64,
}

impl Default for Rules {
    fn default() -> Self {
        Self { stale_days: 90, quiet_days: 30 }
    }
}

fn days_since(ts: &str, now: DateTime<Utc>) -> Option<i64> {
    DateTime::parse_from_rfc3339(ts).ok().map(|t| (now - t.with_timezone(&Utc)).num_days())
}

fn days_until(ts: &str, now: DateTime<Utc>) -> Option<i64> {
    DateTime::parse_from_rfc3339(ts).ok().map(|t| (t.with_timezone(&Utc) - now).num_days())
}

fn usage(last: Option<&str>, created: &str, r: Rules, now: DateTime<Utc>, out: &mut Vec<Signal>) {
    match last.and_then(|l| days_since(l, now)) {
        Some(d) if d >= r.stale_days => out.push(Signal { sev: Sev::High, text: format!("unused for {d} days") }),
        Some(d) if d >= r.quiet_days => out.push(Signal { sev: Sev::Medium, text: format!("quiet for {d} days") }),
        Some(_) => {}
        None => {
            let age = days_since(created, now).unwrap_or(0);
            if age >= 14 {
                out.push(Signal { sev: if age >= r.stale_days { Sev::High } else { Sev::Medium }, text: format!("never used in {age} days") });
            }
        }
    }
}

pub fn build(agents: &[Agent], vaults: &[Vault], mcp: &[McpConnection], shares: &[Share], r: Rules, now: DateTime<Utc>) -> Vec<Item> {
    let vname = |id: &str| vaults.iter().find(|v| v.id == id).map(|v| v.name.clone()).unwrap_or_else(|| id.chars().take(8).collect());
    let mut out = vec![];
    for a in agents {
        let mut s = vec![];
        if a.is_active {
            usage(a.last_active_at.as_deref(), &a.created_at, r, now, &mut s);
            match a.api_key_expires_at.as_deref().and_then(|e| days_until(e, now)) {
                Some(d) if d < 0 => s.push(Signal { sev: Sev::Medium, text: "key already expired".into() }),
                Some(d) if d <= 7 => s.push(Signal { sev: Sev::Low, text: format!("key expires in {d} days") }),
                _ => {}
            }
            if a.expires_at.is_none() && a.api_key_expires_at.is_none() {
                s.push(Signal { sev: Sev::Low, text: "never expires".into() });
            }
            if a.vault_ids.len() >= 3 {
                s.push(Signal { sev: Sev::Medium, text: format!("reaches {} vaults", a.vault_ids.len()) });
            }
        }
        let vs: Vec<String> = a.vault_ids.iter().map(|v| vname(v)).collect();
        out.push(Item {
            key: format!("agent:{}", a.id),
            kind: Kind::Agent,
            id: a.id.clone(),
            name: a.name.clone(),
            detail: format!("{}{}", if a.is_active { "" } else { "disabled · " }, if vs.is_empty() { "no vaults".into() } else { vs.join(", ") }),
            last_used: a.last_active_at.clone(),
            signals: s,
            inert: !a.is_active,
        });
    }
    for c in mcp {
        let mut s = vec![];
        usage(c.last_used_at.as_deref(), &c.created_at, r, now, &mut s);
        if c.expires_at.as_deref().and_then(|e| days_until(e, now)).is_some_and(|d| d > 180) {
            s.push(Signal { sev: Sev::Low, text: "valid for 6+ months".into() });
        }
        let who = c.user_email.clone().unwrap_or_else(|| "someone".into());
        let via = c.agent_name.clone().or(c.vault_name.clone()).unwrap_or_default();
        out.push(Item {
            key: format!("mcp:{}", c.id),
            kind: Kind::Mcp,
            id: c.id.clone(),
            name: c.client_name.clone(),
            detail: format!("approved by {who}{}", if via.is_empty() { String::new() } else { format!(" · {via}") }),
            last_used: c.last_used_at.clone(),
            signals: s,
            inert: false,
        });
    }
    for sh in shares {
        let mut s = vec![];
        let gone = sh.is_expired || sh.max_access_count.is_some_and(|m| sh.access_count >= m);
        if !gone {
            if sh.recipient_type == "anyone_with_link" {
                s.push(Signal { sev: Sev::Medium, text: "anyone with the link".into() });
            }
            if sh.access_count == 0 && days_since(&sh.created_at, now).is_some_and(|d| d >= 7) {
                s.push(Signal { sev: Sev::High, text: format!("never opened in {} days", days_since(&sh.created_at, now).unwrap_or(0)) });
            }
            if sh.max_access_count.is_none_or(|m| m > 5) {
                s.push(Signal { sev: Sev::Low, text: "many reads allowed".into() });
            }
            if sh.expires_at.as_deref().and_then(|e| days_until(e, now)).is_some_and(|d| d > 30) {
                s.push(Signal { sev: Sev::Medium, text: "open for 30+ more days".into() });
            }
        }
        let to = sh.recipient_email.clone().unwrap_or_else(|| sh.recipient_type.replace('_', " "));
        out.push(Item {
            key: format!("share:{}", sh.id),
            kind: Kind::Share,
            id: sh.id.clone(),
            name: sh.secret_path.clone(),
            detail: format!("to {to} · opened {}/{}{}", sh.access_count, sh.max_access_count.map(|m| m.to_string()).unwrap_or_else(|| "∞".into()), if gone { " · finished" } else { "" }),
            last_used: None,
            signals: s,
            inert: gone,
        });
    }
    out.sort_by(|a, b| a.inert.cmp(&b.inert).then(a.worst().unwrap_or(Sev::Low).cmp(&b.worst().unwrap_or(Sev::Low))).then(b.signals.len().cmp(&a.signals.len())).then(a.kind.cmp(&b.kind)));
    out
}

pub fn decision(c: &Cycle, i: &Item) -> Decision {
    c.entries.get(&i.key).map(|e| e.decision).unwrap_or_default()
}

/// revokes that are decided but not done yet
pub fn to_apply<'a>(items: &'a [Item], c: &Cycle) -> Vec<&'a Item> {
    items.iter().filter(|i| !i.inert && decision(c, i) == Decision::Revoke && c.entries.get(&i.key).is_none_or(|e| e.applied.is_none())).collect()
}

pub fn report(items: &[Item], c: &Cycle, org: &str, now: DateTime<Utc>) -> String {
    let mut s = String::new();
    let decided = items.iter().filter(|i| i.inert || decision(c, i) != Decision::Undecided).count();
    s += "# 1Claw access review\n\n";
    s += &format!("- **Org:** {org}\n- **Cycle started:** {}\n- **Report:** {}\n- **Reviewed:** {decided} of {}\n\n", c.started, now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true), items.len());
    for k in [Kind::Agent, Kind::Mcp, Kind::Share] {
        let rows: Vec<&Item> = items.iter().filter(|i| i.kind == k).collect();
        if rows.is_empty() {
            continue;
        }
        let title = match k {
            Kind::Agent => "Agents",
            Kind::Mcp => "MCP connections",
            Kind::Share => "Share links",
        };
        s += &format!("## {title}\n\n| decision | name | detail | findings | note |\n|---|---|---|---|---|\n", k.label());
        for i in rows {
            let e = c.entries.get(&i.key);
            let d = if i.inert {
                "n/a".to_string()
            } else {
                match (decision(c, i), e.and_then(|e| e.applied.as_deref())) {
                    (Decision::Revoke, Some(a)) => format!("revoked ({a})"),
                    (Decision::Revoke, None) => "revoke (pending)".into(),
                    (Decision::Keep, _) => "keep".into(),
                    (Decision::Undecided, _) => "**undecided**".into(),
                }
            };
            let f: Vec<String> = i.signals.iter().map(|x| x.text.clone()).collect();
            s += &format!("| {d} | {} | {} | {} | {} |\n", i.name.replace('|', "/"), i.detail.replace('|', "/"), f.join("; "), e.map(|e| e.note.replace('|', "/")).unwrap_or_default());
        }
        s += "\n";
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ago(d: i64) -> String {
        (Utc::now() - chrono::Duration::days(d)).to_rfc3339()
    }

    #[test]
    fn agent_signals() {
        let now = Utc::now();
        let a = |name: &str, last: Option<i64>, created: i64, vaults: usize| Agent {
            id: name.into(),
            name: name.into(),
            is_active: true,
            created_at: ago(created),
            last_active_at: last.map(ago),
            vault_ids: (0..vaults).map(|i| format!("v{i}")).collect(),
            expires_at: Some(ago(-30)),
            ..Default::default()
        };
        let items = build(&[a("stale", Some(120), 300, 1), a("quiet", Some(40), 300, 1), a("fresh", Some(1), 300, 4), a("ghost", None, 60, 1)], &[], &[], &[], Rules::default(), now);
        let get = |n: &str| items.iter().find(|i| i.name == n).unwrap();
        assert_eq!(get("stale").worst(), Some(Sev::High));
        assert_eq!(get("stale").suggest(), Decision::Revoke);
        assert_eq!(get("quiet").worst(), Some(Sev::Medium));
        assert!(get("fresh").signals.iter().any(|s| s.text == "reaches 4 vaults"));
        assert!(get("ghost").signals[0].text.starts_with("never used"));
        assert_eq!(items[0].name, "stale"); // worst first
    }

    #[test]
    fn shares_and_apply() {
        let now = Utc::now();
        let sh = |id: &str, opened: i64, max: Option<i64>, created: i64, kind: &str| Share { id: id.into(), secret_path: id.into(), recipient_type: kind.into(), access_count: opened, max_access_count: max, created_at: ago(created), expires_at: Some(ago(-60)), ..Default::default() };
        let items = build(&[], &[], &[], &[sh("old", 0, Some(1), 20, "anyone_with_link"), sh("done", 1, Some(1), 20, "anyone_with_link"), sh("ok", 0, Some(1), 1, "external_email")], Rules::default(), now);
        let get = |n: &str| items.iter().find(|i| i.name == n).unwrap();
        assert_eq!(get("old").worst(), Some(Sev::High));
        assert!(get("done").inert);
        let mut c = Cycle::default();
        for k in ["share:old", "share:done"] {
            c.entries.insert(k.into(), Entry { decision: Decision::Revoke, ..Default::default() });
        }
        let todo = to_apply(&items, &c);
        assert_eq!(todo.len(), 1);
        assert_eq!(todo[0].name, "old");
        let r = report(&items, &c, "acme", now);
        assert!(r.contains("| revoke (pending) | old |"));
        assert!(r.contains("**undecided**"));
    }
}
