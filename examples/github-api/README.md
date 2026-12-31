# GitHub Public REST API Sample (`github-api`)

A live public API `xmres` workspace targeting `https://api.github.com` (no local server required), demonstrating:
- **Multi-Environment**: `public` (unauthenticated, 60 req/hr) and `authenticated` (`GITHUB_TOKEN` via `env:` secret)
- **Live Chained Workflow (`repo-discovery`)**: Searches for a repository (`search_query`), extracts `owner` and `repo`, then dynamically fetches repository metadata and recent commits
- **Header & Array Assertions**: `header.etag exists`, `body.0.sha exists`, `body.items.length > 0`

## Run `xmres` Commands

```bash
cd examples/github-api

# Launch interactive TUI
xmres

# Run all tests (or override search_query at runtime)
xmres test --env public
xmres run repo-discovery --env public --var search_query=tokio
```
