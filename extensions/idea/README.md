# OpenFox JetBrains Plugin (thin client)

Thin IntelliJ/Kotlin plugin for OpenFox. **No review logic in Kotlin** — presentation + process management only.

## What it does

- Invokes the local `openfox mcp` external process (argv array, no shell, env-only secrets) to access OpenFox tools.
- Shows findings as IDE annotations/intentions (demoted findings excluded).
- Opens the walkthrough via JCEF loading the loopback `openfox serve` URL (`http://127.0.0.1:8787/`, loopback only).
- If the `openfox` binary is missing on PATH, shows an actionable error notification (never a stack-trace dialog).

## Safety / boundaries

- No review generation in the plugin.
- No network calls beyond loopback `openfox serve`.
- No hosted service, no phone-home.
- Process spawn uses argv arrays only; secrets remain env-only (never passed as argv).
- `plugin.xml` declares minimal platform dependency only; no external network permissions.

## Build (requires local IntelliJ SDK + Gradle)

> Never commit SDK binaries or Gradle wrapper JAR binaries.

```sh
# from extensions/idea/
gradle test        # or ./gradlew test when a local wrapper is present
gradle buildPlugin # produces installable ZIP under build/distributions/
```

Requirements (local, not vendored):
- JDK 17+
- Gradle (local install) or a locally generated wrapper (do not commit wrapper JAR binaries)
- IntelliJ Platform SDK resolved by the IntelliJ Platform Gradle Plugin (configured in `build.gradle.kts`)

## Tests

- `FindingAnnotationMapperTest` — finding→annotation range mapping (0-based), demoted findings excluded, unanchorable findings excluded.
- `OpenFoxBinaryResolverTest` — missing binary yields actionable error notification message (no throw/stack-trace path); present binary resolves.

## Notes

This plugin is a thin client over the OpenFox CLI/MCP contract (see `crates/openfox-cli/src/mcp_cmd.rs` and `crates/openfox-cli/src/serve_cmd.rs`). Any review/graph behavior belongs in the Rust CLI, not here.
