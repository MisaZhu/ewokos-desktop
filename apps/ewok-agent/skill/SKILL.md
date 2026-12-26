---
name: ewok-agent
description: Operate and configure the native local EwokAgent assistant on EwokOS.
---

# EwokAgent (`os.app.EwokAgent`)

Native local AI Agent running inside EwokOS (`nsh`) using a minimal Cordis core and OpenAI-compatible HTTP/HTTPS APIs.

## Configuration (Token-Safe)

API tokens are **never** hardcoded in source code. Configure `/etc/desk/ewok-agent.json` (or `/tmp/ewok-agent.json` for a temporary override), or click **配置** inside the app:

```json
{
  "name": "EwokAgent",
  "provider": "deepseek",
  "apiBase": "https://api.deepseek.com/v1",
  "apiKey": "",
  "model": "deepseek-chat",
  "proxy": "",
  "stream": true,
  "maxTokens": 4096,
  "temperature": 0.7,
  "maxIterations": 16
}
```

Supports both flat config and `cordis_mini`-style `providers.<name>` config (`openai`, `deepseek`, `openrouter`, `qwen`, `moonshot`, `zhipu`, `ollama`, `mlx`).

## Built-in Native Tools

- `read_file` / `write_file` / `list_dir` — EwokOS filesystem access
- `exec` — Local `/bin/shell -c` & `/bin/ewok` CLI execution
- `entity_list` / `entity_state` / `entity_control` — Live EwokOS app & widget inspection and control

## CLI Control

```sh
ewok app open ewok-agent
ewok app state ewok-agent
ewok app control ewok-agent configure apiKey=<YOUR_DEEPSEEK_KEY>
ewok app control ewok-agent send text="列出当前运行的应用"
ewok app control ewok-agent newSession
ewok app control ewok-agent cancel
ewok app control ewok-agent reloadConfig
```
