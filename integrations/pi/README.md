# Pi integration

There is deliberately **no Pi adapter or extension integration in this tree yet**.

OpenFox ships portable review integrations that rely only on documented, stable host
mechanisms: a skill document a host can load (`../agent-skills/openfox-review/SKILL.md`,
copied for Claude Code under `../claude-code/skills/openfox-review/SKILL.md`) and OpenCode
command files using plain `$ARGUMENTS` substitution
(`../opencode/commands/openfox-partition.md`, `../opencode/commands/openfox-resolve.md`).
For Pi, that portable skill is now installable via `openfox install pi`
(project `.agents/skills/openfox-review/SKILL.md`, global `~/.agents/skills/openfox-review/SKILL.md`),
with still no Pi adapter or extension mechanism claimed.

No equivalent Pi extension mechanism has been verified against a maintained Pi release.
Until one is — a documented way for Pi to load a skill or command whose invocation,
argument substitution, and output contract are stable enough to depend on — this folder
contains no commands, no skill files, and no adapter code. Inventing a Pi API surface here
would produce an integration that fails at first real use and misrepresents OpenFox's
provider support.

When a maintained Pi extension mechanism is verified, the integration should reuse the
portable `openfox-review` skill content unchanged: inspect the git diff, group files into
segments, write the summary prologue and risk context, emit findings with severity,
evidence, file path, and line range, validate the canonical Review JSON, and never modify,
commit, or push source. Until then, Pi users can run the same workflow by pointing any
Pi-compatible prompt at that skill document manually.
