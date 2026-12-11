# CI runner setup (Gitea Actions)

The workflow in `.github/workflows/ci.yml` runs on Gitea Actions. Gitea only
runs a job when a runner with a matching label is online:

| Job            | Label            | Status                                  |
|----------------|------------------|-----------------------------------------|
| Windows build  | `windows-latest` | needs a Windows runner (steps below)    |
| macOS build    | `macos-latest`   | disabled in `ci.yml` until a Mac runner exists |

Runner: **gitea-runner v6.2.0** (renamed from `act_runner`),
<https://gitea.com/gitea/runner/releases>. Jobs run in **host** mode, directly
on the machine, using the tools installed on it.

## Windows runner

### 1. Prerequisites on the runner machine

- Visual Studio 2022 Build Tools with the **Desktop development with C++**
  workload (MSVC compiler + Windows SDK)
- Rust via rustup (stable), `rustup default stable`
- Node.js LTS
- Git
- WebView2 runtime (included with Windows 11 / Server 2022+)

The workflow's `actions/setup-node` and `dtolnay/rust-toolchain` steps also
install/select toolchains, but the C++ build tools must already be present.

### 2. Get a registration token

Gitea: **Apps/Azure-Files → Settings → Actions → Runners → Create new runner**.
Copy the token.

### 3. Install and register (PowerShell)

```powershell
New-Item -ItemType Directory -Force C:\gitea-runner | Out-Null
Set-Location C:\gitea-runner
Invoke-WebRequest -OutFile gitea-runner.exe `
  https://gitea.com/gitea/runner/releases/download/v6.2.0/gitea-runner-6.2.0-windows-amd64.exe
.\gitea-runner.exe config init
.\gitea-runner.exe register --no-interactive `
  --instance https://gitea.uk.local:3001 `
  --token "PASTE_TOKEN_HERE" `
  --name windows-runner `
  --labels windows-latest:host
```

Paste the real token in place of `PASTE_TOKEN_HERE`, keeping the quotes.

### 4. Run it

To try it out, run it in a console (stop with Ctrl+C):

```powershell
.\gitea-runner.exe daemon --config C:\gitea-runner\config.yaml
```

To run it permanently as a Windows service, use an **elevated** Command Prompt:

```bat
sc.exe create gitea-runner binPath= "\"C:\gitea-runner\gitea-runner.exe\" daemon --config \"C:\gitea-runner\config.yaml\"" start= auto
sc.exe start gitea-runner
```

The service writes `gitea-runner.log` next to the executable. The service
account needs the tools from step 1 on its `PATH` (install them machine-wide,
or run the service as the user who installed them).

### 5. Check

In Gitea the runner shows as **Idle** under Settings → Actions → Runners.
Push a commit (or run the workflow manually) and the **CI** workflow builds
the app; the unsigned `.msi` and `-setup.exe` appear as artifacts of the run.

## Internal certificate

If `register` fails with a certificate error, the Gitea server uses a
certificate from an internal CA. Import that CA into the runner machine's
**Trusted Root Certification Authorities** store and try again.

## macOS runner (later)

Same steps on the Mac with the `darwin-arm64` or `darwin-amd64` binary, label
`macos-latest:host`, and Xcode command-line tools instead of Visual Studio.
Then uncomment the macOS entry in `.github/workflows/ci.yml`.
