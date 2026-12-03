# 09 — Auto-update, and who can publish a signed release

Researched 2026-12-02. Two questions from the owner, now that releases are signed (ADR 0026):
1. How should the app update itself? The owner chose: notify in the Panel, one click installs, stable releases only, prereleases opt-in.
2. Can anyone but the owner produce a release that Windows shows as signed by them?

Markers as in 07: **(verified)** read in a primary source or this repository's own API; **(inferred)** reasoning from those; **(low confidence)** needs checking.

## 1. Who can make a signed release today

A file signed by the owner's certificate needs:
1. a run of `release.yml` in the `release` environment, which Azure trusts through the managed identity's federated credential (`repo:reconbot@25966/blinkengraphs-win@1466144742:environment:release`, docs/signing.md);
2. code in that run that calls the signing action, or just asks for the job's OIDC token.

What can start such a run (verified from the repository API, 2 Dec):

| Path | Who | State |
|---|---|---|
| Push or merge to `main` | anyone with write access | **`main` has no branch protection; the "Protect Main" ruleset (no deletion, no force-push, linear history, pull requests required) exists but its enforcement is `disabled`** |
| `workflow_dispatch` of `release` with a tag | anyone with write access | allowed; the environment admits `v*` tags (owner's setting, not readable from here) |
| Pull requests from forks | outsiders | `pull_request_creation_policy: collaborators_only`; fork runs never receive the `release` environment or `id-token` (verified, GitHub docs) |
| Tag pushes | write access | don't trigger `release` |

Who has write access: the owner, and **the Claude GitHub App installation, whose token reports `admin: true, push: true`** (verified). This session merged PRs to `main` with it all day, at the owner's request; each merge ran a signed build. Collaborator lists can't be read from here.

Weaknesses, most serious first:

1. **Any code that runs in the signing job can sign.** `release.yml` builds in the same job that holds `id-token: write` and the Azure login. A malicious dependency's `build.rs` or proc-macro runs there; it can ask for the job's OIDC token (`ACTIONS_ID_TOKEN_REQUEST_URL`) and sign whatever it likes as the owner (inferred: GitHub scopes the token to the job, not the step; [GitHub: OIDC permission per job](https://github.blog/changelog/2023-06-15-github-actions-securing-openid-connect-oidc-token-permissions-in-reusable-workflows/)). `id-token: write` is also granted to every job in the workflow, not just the one that signs.
2. **`main` is unprotected,** so one compromised credential with push access is one push from a signed build.
3. **Release assets are mutable.** The 4.x and 5.0.0 releases report `"immutable": false`; anyone with write access can replace an MSI after publishing. GitHub's [immutable releases](https://docs.github.com/en/code-security/concepts/supply-chain-security/immutable-releases) lock the assets and the tag once published (GA [October 2025](https://github.blog/changelog/2025-10-28-immutable-releases-are-now-generally-available/)); existing releases stay mutable unless republished.
4. **Secret scanning, push protection and Dependabot alerts are off** (verified), though free for public repositories.
5. **The Claude GitHub App has admin.** Fine while the owner directs it, but it's a standing credential that can push to `main`.

### Recommendations

In the repository (code, this PR's follow-up):
- **Split build from signing.** A `build` job with no environment and only `contents: read` compiles and uploads unsigned files; a `sign` job in the `release` environment with `id-token: write`, no checkout of code that runs, downloads them, signs, verifies, builds the MSI from signed exes, signs it, and uploads. No third-party code but the two Azure actions runs where the token exists. Set `permissions` per job; drop the workflow-wide `id-token: write`.
- **Publish releases as drafts, attach assets, then publish**, as GitHub recommends for immutability. Done: release-please drafts with `force-tag-creation`, and `gh release create` with files drafts, uploads, then publishes ([gh manual](https://cli.github.com/manual/gh_release_create)). 5.1.0 confirmed it: release-please-action set `release_created` for the draft, and `publish` attached the four files and then published (verified, 3 Dec).

In GitHub settings (owner only; this session can't read or change them):
- **Enable the "Protect Main" ruleset** (it's written, only disabled). Requiring pull requests means release-please and this session's merges still work (they go through PRs); direct pushes stop. Add yourself as a bypass actor if you want an escape hatch.
- **Enable release immutability:** Settings → General → Releases → *Enable release immutability*. Applies to new releases.
- **`release` environment:** keep deployment branches to `main` and `v*`; optionally add yourself as a **required reviewer**, so every signing run waits for your click. The cost: every push to `main` (each prerelease) waits too.
- **Turn on secret scanning, push protection and Dependabot alerts** (Settings → Code security).
- **Narrow the Claude GitHub App** to the repositories it needs, and consider read-only where it doesn't need to merge.
- In Azure: the managed identity holds only *Certificate Profile Signer* on the account (plus Reader on the resource group, which signing doesn't need).

## 2. Auto-update

### Options

| Approach | Fit |
|---|---|
| **In-app check of GitHub Releases, download the MSI, verify, run `msiexec`** | Keeps the MSI and per-user installs, no new packaging. Chosen. |
| winget | Users run `winget upgrade`; no in-app prompt. Worth publishing a manifest later as a second channel. |
| MSIX / App Installer | Built-in updates, but a different package, sandbox and no per-machine MSI; a rewrite of the installer. |
| Velopack / Squirrel | Their own installer format; replaces WiX and the dual-scope MSI (ADR 0010). |

### Design (proposal; decided in ADR 0028, which pins the publisher to the running exe's own signature rather than a named subject and root)

- **Check:** once a day and at launch, `GET https://api.github.com/repos/reconbot/blinkengraphs-win/releases/latest` (stable) or the release list (prereleases, when opted in). Unauthenticated limit is 60 requests an hour per IP, far above a daily check. No account, no telemetry. Compare with `model::VERSION` by `ipc::newer`, so prerelease ordering is consistent (ADR 0027).
- **Offer:** the Panel shows "Update to 5.1.0" with the release notes link; one click downloads. Nothing installs without the click. A setting turns checking off.
- **Download:** the MSI for this machine's architecture, into `%LOCALAPPDATA%\blinkengraphs\updates`, over HTTPS (WinHTTP, as the Public Address lookup already uses; ADR 0021).
- **Verify before running, all must pass:**
  1. **Digest:** the asset's `digest` (`sha256:…`) from the release API matches the downloaded bytes (the API returns it per asset; verified in this repo's release JSON).
  2. **Signature:** `WinVerifyTrust` says the MSI's Authenticode signature is valid.
  3. **Signer:** the leaf certificate's subject is the owner's (the CN the release job reports), and it chains to *Microsoft Identity Verification Root Certificate Authority 2020* through Microsoft's ID Verified code-signing CAs (chain from a [Microsoft Q&A signtool output](https://learn.microsoft.com/en-us/answers/questions/5929307/); low confidence on exact CA names, so pin the root and subject, not intermediates). Artifact Signing certificates are short-lived and renew, so pin the subject and root, never a thumbprint (low confidence on the lifetime; not found in Microsoft's docs).
  4. **Version:** the MSI's ProductVersion is newer than ours (ADR 0027's numeric form).
- **Install:** `msiexec /i <msi> /passive` with the same scope as the installed product. Per-user needs no elevation; per-machine triggers UAC. Restart Manager closes the tray and relaunches it (tested since ADR 0024 for the 4.2 upgrade).
- **What this protects against:** a replaced asset (digest and signature), a compromised GitHub account without the signing key (signature), a signature by anyone else Microsoft verified (subject pin). It does **not** protect against a signed build of malicious code from `main`, which is what §1's recommendations are for.

### Open questions for the owner

- Required reviewer on the `release` environment: safer, but every prerelease waits for a click. Reviewer only for stable releases needs a second environment.
- Should prerelease opt-in exist at all for other users, or be the owner's own testing channel?
