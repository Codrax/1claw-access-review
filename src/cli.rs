// Headless commands, for a quarterly cron or a CI check.

use crate::api::{Client, Credentials, KeyKind, Revoked};
use crate::config::{self, Settings};
use crate::data::fetch;
use crate::review::{self, Decision, Kind, Rules, Sev};
use std::io::IsTerminal;

const HELP: &str = "access-review: who still has access to your 1Claw org, and should they

usage:
  access-review                        open the app
  access-review list [--json]          agents, MCP connections and share links with findings
  access-review stale [--days 90]      only what looks unused; exit 1 if there is any (for CI)
  access-review report [-o FILE]       markdown report of the current review cycle
  access-review revoke KEY... [--yes]  disable an agent / disconnect MCP / revoke a share
                                       KEY looks like agent:<id>, mcp:<id> or share:<id>

Uses ONECLAW_API_KEY or the key saved with 'remember me'.";

fn flag(a: &[String], n: &str) -> Option<String> {
    a.iter().position(|x| x == n).and_then(|i| a.get(i + 1).cloned())
}

fn client(s: &Settings) -> Result<Client, String> {
    let key = std::env::var("ONECLAW_API_KEY").ok().filter(|k| !k.trim().is_empty()).or_else(|| (!s.api_key.is_empty()).then(|| s.api_key.clone())).ok_or("no api key: set ONECLAW_API_KEY or use 'remember me' in the app")?;
    let mut c = Client::new(Credentials {
        base_url: std::env::var("ONECLAW_BASE_URL").unwrap_or_else(|_| s.base_url.clone()),
        kind: if key.starts_with("ocv_") { KeyKind::Agent } else { KeyKind::User },
        api_key: key.trim().to_string(),
    });
    c.login()?;
    Ok(c)
}

pub fn revoke_one(c: &mut Client, kind: Kind, id: &str) -> Result<Revoked, String> {
    match kind {
        Kind::Agent => c.disable_agent(id),
        Kind::Mcp => c.disconnect_mcp(id),
        Kind::Share => c.revoke_share(id),
    }
}

pub fn run(args: &[String]) -> Option<i32> {
    let cmd = args.get(1)?.as_str();
    if matches!(cmd, "-h" | "--help" | "help") {
        println!("{HELP}");
        return Some(0);
    }
    if !matches!(cmd, "list" | "stale" | "report" | "revoke") {
        return None;
    }
    let rest = &args[2..];
    let r = (|| -> Result<i32, String> {
        let mut c = client(&Settings::load())?;
        let d = fetch(&mut c)?;
        for m in &d.missing {
            eprintln!("note: couldn't read {m}");
        }
        let days = flag(rest, "--days").and_then(|v| v.parse().ok()).unwrap_or(90);
        let items = d.items(Rules { stale_days: days, ..Rules::default() });
        match cmd {
            "list" | "stale" => {
                let only = cmd == "stale";
                let rows: Vec<_> = items.iter().filter(|i| !only || (!i.inert && i.worst() == Some(Sev::High))).collect();
                if rest.iter().any(|a| a == "--json") {
                    let v: Vec<_> = rows.iter().map(|i| serde_json::json!({ "key": i.key, "kind": i.kind.label(), "name": i.name, "detail": i.detail, "findings": i.signals.iter().map(|s| &s.text).collect::<Vec<_>>(), "suggest": format!("{:?}", i.suggest()).to_lowercase() })).collect();
                    println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
                } else {
                    for i in &rows {
                        let f: Vec<&str> = i.signals.iter().map(|s| s.text.as_str()).collect();
                        println!("{:<7} {:<14} {:<28} {}", if i.inert { "-" } else { match i.suggest() { Decision::Revoke => "REVOKE?", _ => "ok" } }, i.kind.label(), i.name, f.join("; "));
                    }
                }
                Ok(i32::from(only && !rows.is_empty()))
            }
            "report" => {
                let r = review::report(&items, &config::load_cycle(), &format!("{} agents", d.agents.len()), chrono::Utc::now());
                match flag(rest, "-o") {
                    Some(p) => std::fs::write(p, r).map(|_| 0).map_err(|e| e.to_string()),
                    None => {
                        print!("{r}");
                        Ok(0)
                    }
                }
            }
            _ => {
                let keys: Vec<&String> = rest.iter().filter(|a| !a.starts_with("--")).collect();
                if keys.is_empty() {
                    return Err("revoke needs at least one KEY (see access-review list)".into());
                }
                let targets: Vec<_> = keys.iter().map(|k| items.iter().find(|i| &i.key == *k).ok_or(format!("unknown {k}"))).collect::<Result<_, _>>()?;
                if !rest.iter().any(|a| a == "--yes") {
                    if !std::io::stdin().is_terminal() {
                        return Err("pass --yes to revoke without a prompt".into());
                    }
                    for t in &targets {
                        println!("  {} {}", t.kind.label(), t.name);
                    }
                    eprint!("revoke these {}? [y/N] ", targets.len());
                    let mut a = String::new();
                    let _ = std::io::stdin().read_line(&mut a);
                    if !a.trim().eq_ignore_ascii_case("y") {
                        return Ok(1);
                    }
                }
                let mut cyc = config::load_cycle();
                let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
                let mut bad = 0;
                for t in targets {
                    match revoke_one(&mut c, t.kind, &t.id) {
                        Ok(r) => {
                            println!("{} {}{}", t.key, t.name, if r == Revoked::Queued { "  (queued for approval)" } else { "" });
                            let e = cyc.entries.entry(t.key.clone()).or_default();
                            e.decision = Decision::Revoke;
                            e.at = now.clone();
                            e.applied = Some(if r == Revoked::Queued { "queued".into() } else { now.clone() });
                        }
                        Err(e) => {
                            bad += 1;
                            eprintln!("{} failed: {e}", t.key);
                        }
                    }
                }
                config::save_cycle(&cyc);
                Ok(i32::from(bad > 0))
            }
        }
    })();
    Some(r.unwrap_or_else(|e| {
        eprintln!("access-review: {e}");
        2
    }))
}
