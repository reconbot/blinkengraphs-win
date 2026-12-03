# Releases are signed by Azure Artifact Signing from CI

Unsigned builds make SmartScreen warn on every download, and ADR 0025's service will trust only clients signed as it is. The owner chose Azure Artifact Signing over SignPath (free, but published as "SignPath Foundation") and an OV certificate (a hardware-bound key that CI can't hold).

- **What is signed:** both exes before they go into the MSI, then the MSI. The portable zip holds the signed exes. Every release and every prerelease (ADR 0027); never PR builds, which can't reach Azure.
- **No stored secret.** The release workflow's build job runs in the `release` environment. A user-assigned managed identity trusts an OIDC token from that environment of this repository alone (a federated credential), and holds only *Artifact Signing Certificate Profile Signer*. A managed identity rather than an app registration: it lives with the signing account, and has no secret to leak or rotate. The environment accepts only `main` and `v*` tags.
- **Signing jobs run nothing else.** `build` compiles in a job with no environment and no OIDC token, because every crate's build script runs there. `sign-exes` and `sign-msi` hold the token and run only the Azure login and signing actions on downloaded files; `package` builds the MSI from the signed exes in between, without the token (research 09).
- **Published only when complete.** release-please creates each release as a draft with its tag (`draft`, `force-tag-creation`); `publish` attaches the signed files and then publishes it. Prereleases go through `gh release create`, which does the same. So release immutability, once enabled, locks a release with all its files ([GitHub: immutable releases](https://docs.github.com/en/code-security/concepts/supply-chain-security/immutable-releases)).
- **Off until set up.** Signing runs when the environment's `SIGNING_ACCOUNT` variable is set; until then builds are unsigned, as before. With it set, the job fails unless each signature is valid and timestamped.
- **Publisher:** the validated individual identity of the owner. It appears on every download.

Setup: `docs/signing.md`.
