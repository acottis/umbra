# Umbra

Terminal chat client for an OpenAI-compatible LLM, with file, shell, and web tools.

```sh
cargo run
```

## Environment

- `ANTHROPIC_BASE_URL` — default `http://localhost:8080`
- `ANTHROPIC_MODEL`
- `ANTHROPIC_AUTH_TOKEN`

`~/.umbra/system.md` — system prompt sent with every request. Absent or empty means no instructions are sent.
