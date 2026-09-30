# Recorded agent sessions

`claude-write.jsonl`: Claude Code 2.1.285 (`claude -p --output-format stream-json
--input-format stream-json --verbose --include-partial-messages --permission-prompt-tool
stdio --model haiku`) asked to "Create a file named hello.txt containing exactly the word hi.
Use the Write tool. Then reply done." Its stdout, one message per line: the answer to the
`initialize` control request first, then the turn, including the `can_use_tool` control
request the client answered `allow`. Sanitized: the working directory is `/work/demo`,
signatures, uuids, account details and hook output are removed, the command and model lists
are cut down, and the tool input JSON deltas are dropped (they split paths across lines).
