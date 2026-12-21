# Third-Party Notices

OpenFox is a standalone implementation. The only third-party content
shipped in this repository is the vendored Mermaid browser bundle
recorded below; everything else is original OpenFox code under the
Apache License 2.0 (see `LICENSE`).

---

## Mermaid (vendored browser bundle)

- Vendored file: `crates/openfox-render/assets/mermaid.min.js` (mermaid 11.15.0, UMD bundle, 3,312,967 bytes), with the upstream license copied to `crates/openfox-render/assets/mermaid-LICENSE.txt`.
- License: MIT — `Copyright (c) 2014 - 2022 Knut Sveidqvist` (see the copied license file).
- Status: clean (MIT); injected inline into exported HTML only when a review carries a Mermaid diagram (ADR-0014), under the hash-locked CSP. Diagram sources reach it as text only.

| Source path | Version | License | Status | Required notice / observed behavior |
|---|---|---|---|---|
| `assets/mermaid.min.js` (vendored in this repo) | 11.15.0 | MIT | clean | Include the copyright line above; license text copied alongside the bundle |
