// One fetch of everything a review looks at. Shared by the app and the CLI.

use crate::api::{Agent, Client, McpConnection, Share, Vault};
use crate::review::{self, Item, Rules};

pub struct Data {
    pub agents: Vec<Agent>,
    pub vaults: Vec<Vault>,
    pub mcp: Vec<McpConnection>,
    pub shares: Vec<Share>,
    /// parts we couldn't read (e.g. MCP list needs admin to see everyone's)
    pub missing: Vec<String>,
}

pub fn fetch(c: &mut Client) -> Result<Data, String> {
    let agents = c.agents()?;
    let mut missing = vec![];
    let vaults = c.vaults().unwrap_or_default();
    let mcp = c.mcp().unwrap_or_else(|e| {
        missing.push(format!("MCP connections ({e})"));
        vec![]
    });
    let shares = c.shares().unwrap_or_else(|e| {
        missing.push(format!("share links ({e})"));
        vec![]
    });
    Ok(Data { agents, vaults, mcp, shares, missing })
}

impl Data {
    pub fn items(&self, r: Rules) -> Vec<Item> {
        review::build(&self.agents, &self.vaults, &self.mcp, &self.shares, r, chrono::Utc::now())
    }
}
