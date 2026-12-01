# Code Signing Policy (`ai-token-hud`)

> **中文摘要**：本项目的 Windows 官方发行版采用 [SignPath.io](https://signpath.io/) 提供的免费开源代码签名服务，并由 [SignPath Foundation](https://signpath.org/) 颁发证书（系统弹窗中的已验证发布者名称将显示为 **SignPath Foundation**）。所有发行二进制均通过 GitHub Actions 公开、可追溯的流水线直接从本仓库源码构建；项目本身不收集、不上传任何用户遥测或隐私数据。

---

## 1. Attribution & Publisher Notice

Free code signing provided by [SignPath.io](https://signpath.io/), certificate by [SignPath Foundation](https://signpath.org/).

Windows users verifying the digital signature of official `ai-token-hud.exe` releases will see **SignPath Foundation** listed as the verified publisher.

---

## 2. Scope of Signed Artifacts

Only official Windows release binaries built by the automated GitHub Actions release workflow ([`.github/workflows/release.yml`](.github/workflows/release.yml)) from signed/tagged releases (`v*`) on GitHub-hosted runners (`windows-latest`) are eligible for signing:

- **Signed**: `ai-token-hud.exe` packaged inside `ai-token-hud-<tag>-windows-x64.zip` on [GitHub Releases](https://github.com/WuDuKangBaZi/ai-token-hud/releases).
- **Not signed**:
  - Local developer builds (`cargo build` / `cargo build --release`).
  - Pull request or branch CI verification builds ([`.github/workflows/ci.yml`](.github/workflows/ci.yml)).
  - Linux binaries (`ai-token-hud-<tag>-linux-x64.tar.gz`, verified via `SHA256SUMS.txt` and GitHub build provenance).
  - Any third-party forks, redistributions, or bundled external tools (no third-party binaries are bundled).

---

## 3. Source Integrity & Build Provenance

- **Open Source License**: `ai-token-hud` is licensed under the [MIT License](LICENSE).
- **Public Repository**: All source code is publicly hosted at <https://github.com/WuDuKangBaZi/ai-token-hud>.
- **Trusted CI Environment**: Release artifacts are built from clean checkouts on standard GitHub-hosted runners (`windows-latest` and `ubuntu-22.04`) using `--locked` dependencies (`Cargo.lock`), verified via unit tests (`cargo test --locked`) and PE resource checks (`build.rs`), and submitted to SignPath through the official `signpath/github-action-submit-signing-request` integration using GitHub artifact verification (`github-artifact-id`).

---

## 4. Team Roles & Governance

To protect the integrity of signed releases, responsibilities are separated and protected by Multi-Factor Authentication (MFA) on both GitHub and SignPath:

| Role | Responsibility | Designated Maintainer(s) |
| :--- | :--- | :--- |
| **Author / Committer** | Authors code changes and pull requests | `@WuDuKangBaZi` |
| **Reviewer** | Reviews changes, dependencies (`Cargo.lock`), and CI results before release | `@WuDuKangBaZi` |
| **Signing Approver** | Manually reviews and approves release-signing requests in the SignPath dashboard | `@WuDuKangBaZi` |

Release signing requests for production (`release-signing`) require explicit verification that the tag version matches `Cargo.toml` and that CI checks have passed.

---

## 5. Privacy Policy & End-User Conditions

`ai-token-hud` strictly respects user privacy and complies with the SignPath Foundation Conditions for End User Interactions:

- **No Telemetry, Analytics, or Crash Reporting**: The application collects zero telemetry, usage analytics, advertising identifiers, or background crash reports.
- **Local-Only Storage**: Usage statistics, incremental SQLite cache (`native_cache.db`), channel presets (`providers.json`), and configuration (`config.json`) remain strictly on the user's local machine under `~/.ai-token-hud/` (with `0600` permissions on Linux for credential-bearing files).
- **Read-Only Log Inspection**: Session logs and third-party SQLite databases (such as CC Switch) are opened read-only. Local AI CLI configuration files are only modified when the user explicitly initiates a channel switch in the UI/tray, with automatic initial backup.
- **Explicit Network Connections**: The application initiates outbound HTTPS requests **only** for the following transparent, user-controlled or optional features (each configurable or disableable in Settings):

| Feature | Destination | Trigger / Opt-out |
| :--- | :--- | :--- |
| Currency exchange rate sync | `open.er-api.com`, `api.exchangerate-api.com` | Optional; can be disabled in Settings |
| Online model pricing catalog sync | `models.dev`, `openrouter.ai` | User-triggered or optional sync in Pricing tab |
| Application update check & download | `api.github.com`, `github.com` | Optional auto-check (can be disabled); download/install occurs only on explicit user click |
| Provider latency test & model list fetch | User-configured API base URL | Triggered only when the user clicks Test / Fetch Models |

---

## 6. Key Protection & Incident Response

- **HSM-Backed Key Isolation**: Project maintainers never generate, access, export, or store SignPath private signing keys. All keys reside exclusively inside SignPath's Hardware Security Modules (HSMs).
- **Revocation & Compromise Protocol**: If a build compromise, unauthorized secret access, or unintended signed release is ever suspected:
  1. Immediately disable the release workflow and revoke/rotate `SIGNPATH_API_TOKEN` and GitHub credentials.
  2. Halt distribution and mark affected GitHub Releases as compromised/revoked.
  3. Immediately notify **SignPath Foundation** (<https://signpath.org/>) to investigate and revoke the affected certificate or signature if required.
