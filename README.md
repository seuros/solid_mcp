# SolidMCP

An MCP edge for Rails. SolidMCP is a small Rust server that speaks the Model
Context Protocol to clients and runs your Rails app behind it, so
[ActionMCP](https://github.com/seuros/action_mcp) tools keep working while the
connections, streams and waiting happen outside Puma.

```mermaid
flowchart LR
    client([MCP client]) -- MCP --> edge["solid_mcp (Rust, mcp-host)<br/>connections, sessions,<br/>streams, questions"]
    edge -- "docking<br/>(Unix socket)" --> rails["your Rails app (shuttlebay)<br/>Gateway, tools, ActionMCP"]
```

## When you need it

ActionMCP alone serves MCP from your app server, and that is enough for most
apps: short tool calls, stateless clients, a handful of users.

Reach for SolidMCP when that stops being enough:

- **Long-lived connections.** SSE streams and stateful 2025-11-25 sessions hold a
  Puma thread for as long as they stay open. The edge holds them instead; Rails
  threads only run tool calls.
- **Asking the user.** A tool that calls `request_input!` waits on a person.
  The edge keeps that wait, on both protocols: stateful sessions are asked in the
  call, stateless clients get `input_required` and retry. No Rails thread waits.
- **Many clients, slow clients.** Every request is read in full before it reaches
  a Rails thread, waits in the edge's queue when all threads are busy, and a call
  that hangs gets its worker recycled.
- **No app server for MCP.** SolidMCP starts, restarts and drains the Rails
  processes itself. Your web traffic stays on whatever serves it today.

## How it works

`solid_mcp serve` starts your app with
[shuttlebay](https://github.com/seuros/shuttlebay) (preloaded, forked workers,
one docking link per thread) and talks to it over a Unix socket. Rails answers
four calls:

- `describe`: what the app serves.
- `identify`: runs your ActionMCP Gateway on what the client sent
  (`Authorization`, the headers you allow, the client address).
- `manifest`: the tools that caller sees.
- `dispatch`: one MCP request, run by ActionMCP as that caller.

Sessions and pending questions belong to the caller's exact credentials.

## Requirements

- **PostgreSQL.** Rails reaches the edge with `LISTEN`/`NOTIFY`. Other databases
  have no equivalent, and supporting them would mean maintaining a bespoke
  push/pub-sub layer, so SolidMCP runs on PostgreSQL only. If that changes, PRs
  are welcome: whoever adds another database maintains that subsystem, with their
  name on it. Installing PostgreSQL 18 is easier and cheaper.
- Ruby 4.0+, Rails 8.1+, ActionMCP 0.300+.

## Install

```ruby
# Gemfile
gem "solid_mcp"
```

The edge binary ships inside the platform gem: `arm64-darwin`, `x86_64-darwin`,
`x86_64-linux-gnu`, `aarch64-linux-gnu`, `x86_64-linux-musl`. Elsewhere, build it and
point `SOLID_MCP_BINARY` at it:

```sh
cargo install --git https://github.com/seuros/solid_mcp
```

Mark tools that ask the user, so clients that cannot answer are turned away
before the tool runs (`requires_consent!` implies it):

```ruby
class PlanTripTool < ApplicationMCPTool
  asks_for_input!

  def perform
    answer = request_input!(prompt: "Where to?", requested_schema: { ... })
    # ...
  end
end
```

## Run

From the app's directory:

```sh
bundle exec solid_mcp serve
```

| Variable | Default | |
|---|---|---|
| `SOLID_MCP_BIND` | `127.0.0.1:62770` | Where MCP clients connect |
| `SOLID_MCP_ENDPOINT` | `/mcp` | |
| `SOLID_MCP_PUBLIC` | off | Bind beyond loopback |
| `SOLID_MCP_ALLOWED_ORIGINS` | | Comma-separated browser origins |
| `SOLID_MCP_AUTH_HEADERS` | | Headers, besides `Authorization`, your Gateway reads |
| `SOLID_MCP_RESOURCE_METADATA` | | RFC 9728 protected-resource metadata URL, named in every 401 for OAuth clients |
| `SOLID_MCP_APP_DIR` | current directory | |
| `SOLID_MCP_BINARY` | the platform gem's | The edge binary the launcher runs |
| `SOLID_MCP_WORKERS` / `SOLID_MCP_THREADS` | `0` / `5` | Rails processes and threads |
| `SOLID_MCP_DISPATCH_TIMEOUT` | `120` | Seconds a tool call may run |
| `SOLID_MCP_IDENTITY_TTL` | `30` | Seconds a caller's identity is reused |
| `SOLID_MCP_REQUEST_STATE_KEY_BASE64` | random | Share it across edges behind one endpoint |
| `SOLID_MCP_RAILS_URL` | | Reach a Rails running elsewhere instead (needs `SOLID_MCP_RPC_TOKEN_BASE64`, which must decode to visible ASCII text: it travels in an `Authorization` header) |
| `SOLID_MCP_LOG` | `info` | |

`GET /up` and `GET /health` answer `200` while Rails answers the edge's probe (every
five seconds) and, when the edge runs it, its bay has a live thread; `503` otherwise. An
endpoint set to one of those paths keeps it.

## Status

0.x, moving fast. Not every MCP feature is implemented: they are added when I need
them or when someone needs them. Today the edge serves tools, prompts, resources,
resource templates and completions.

Each caller's catalog (every tool, prompt, resource and template it can see) reaches
the edge in one reply of at most 8 MiB, refreshed when the caller's identity is
looked up again. Resources a template lists are meant to be a handful of entry
points; one per database row belongs behind the template instead.

Completion answers carry values only: when Rails refuses one or has more than 100
matches, the client gets the values without the reason or `hasMore`.

Gateways that authenticate through Rack middleware (Warden, Devise JWT) don't work
behind the edge yet: the Gateway sees the request's headers, not a request that went
through the app's middleware.

## License

MIT.
