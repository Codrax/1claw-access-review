# 1claw-access-review

The quarterly "who still has access?" review, for [1Claw](https://1claw.co). Every agent, every MCP connection and every open share link in one list, each with a reason it might not need access any more. Mark each one **keep** or **revoke**, apply the revokes in one go, and export a report for your auditor.

![Review](docs/screenshots/review.png)

Access piles up: a hackathon agent nobody deleted, an MCP connection from someone's old laptop, a share link that was never opened. SOC 2 and ISO 27001 want a periodic access review anyway. This makes it a 15-minute job.

## What it does

- **One list** of:
  - **agents**: their vaults, last activity, expiry and key expiry
  - **MCP connections**: which client, who approved it, which agent or vault, last use
  - **outbound share links**: who they're for, how many reads are left, how long they stay open
- **Findings on every row:**
  - *unused for 143 days*, *never used in 61 days*, *quiet for 38 days*
  - *reaches 3 vaults*, *never expires*, *key expires in 3 days*
  - *anyone with the link*, *never opened in 12 days*, *open for 30+ more days*

  The worst rows come first. The stale threshold is adjustable (default 90 days).
- **A suggestion** per row: revoke when something's clearly unused, keep otherwise. **Accept suggestions** fills in every undecided row, and you still check them.
- **Notes** for the report ("owner left in October, nothing calls it").
- **Apply.** A confirm lists everything first, then:
  - agents are **disabled, not deleted**, so a wrong call is one click to undo on 1claw.co
  - MCP connections are disconnected, which revokes their tokens
  - share links are revoked
  - changes your org requires approval for show as *queued*
- **Progress** ("8 of 11 decided") is saved between sessions (`review.json`: ids, decisions and notes, no secrets). Start a fresh cycle each quarter.
- **Export** a Markdown report: who reviewed what, the decision, findings and notes, per kind.

| | |
|---|---|
| ![Attention](docs/screenshots/attention.png) | ![MCP](docs/screenshots/mcp.png) |
| Only what needs a look | MCP connections |
| ![Shares](docs/screenshots/shares.png) | ![Confirm](docs/screenshots/confirm.png) |
| Share links | Applying the revokes |

![Light](docs/screenshots/light.png)

*(screenshots use a fake local 1Claw server with a made-up org)*

## CLI

```sh
access-review list                  # everything, with findings and a suggestion
access-review stale --days 90       # only clearly unused things; exit 1 if there are any
access-review revoke agent:<id> mcp:<id> share:<id>   # asks first, or --yes
access-review report -o q4-review.md
```

`stale` works as a scheduled check: run it monthly in CI and it fails while forgotten access is still around.

It uses `ONECLAW_API_KEY`, or the key saved with *Remember me* in the app. Use an owner or admin key: other keys only see their own MCP connections.

## 1Claw endpoints it uses

| What | Endpoint |
|---|---|
| sign in | `POST /v1/auth/api-key-token` |
| agents, vault names | `GET /v1/agents`, `GET /v1/vaults` |
| MCP connections | `GET /v1/mcp/oauth/connections`, `DELETE /v1/mcp/oauth/connections/{id}` |
| share links | `GET /v1/shares/outbound`, `DELETE /v1/share/{id}` |
| disable an agent | `PATCH /v1/agents/{id}` with `is_active: false` (a `202` means queued for approval) |

## Building

```sh
cargo build --release
```

Linux needs `libxkbcommon-dev libgl1-mesa-dev libwayland-dev`.

```
src/
  review.rs  findings, suggestions, saved decisions, markdown report (unit tested)
  data.rs    one fetch of everything a review looks at
  cli.rs     list / stale / report / revoke
  app.rs ui.rs  the GUI
  api.rs theme.rs  shared with the other 1claw-* apps
```

MIT licensed.
