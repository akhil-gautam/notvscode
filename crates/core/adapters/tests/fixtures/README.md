# Recorded agent sessions

`claude-write.jsonl`: Claude Code 2.1.285 (`claude -p --output-format stream-json
--input-format stream-json --verbose --include-partial-messages --permission-prompt-tool
stdio --model haiku`) asked to "Create a file named hello.txt containing exactly the word hi.
Use the Write tool. Then reply done." Its stdout, one message per line: the answer to the
`initialize` control request first, then the turn, including the `can_use_tool` control
request the client answered `allow`. Sanitized: the working directory is `/work/demo`,
signatures, uuids, account details and hook output are removed, the command and model lists
are cut down, and the tool input JSON deltas are dropped (they split paths across lines).

`codex-write.jsonl`: Codex 0.153.4 (`codex app-server`) asked the same over `thread/start`
and `turn/start`: its answers to `initialize`, `thread/start` and `turn/start`, then the
turn's notifications in order. Sanitized: the working directory is `/work/demo`, the home
directory `/home/user`; hook, MCP startup, rate limit and remote control notifications, the
commands the agent ran to read its own plugins, a failed first attempt and the end of the
final message are removed. The user's approval reviewer approved the edit, so the recording
has no approval request; the tests ask one where the reviewer ran.
