param(
  [switch]$All,
  [switch]$SkipGitEmailCheck
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root

try {
  $hasGit = Test-Path ".git"
  $stagedMode = $false
  $filesToScan = @()

  if (-not $All -and $hasGit) {
    $staged = @(git diff --cached --name-only --diff-filter=ACM 2>$null | Where-Object { $_ -and $_.Trim().Length -gt 0 })
    if ($staged.Count -gt 0) {
      $filesToScan = $staged
      $stagedMode = $true
      Write-Host "Security check mode: STAGED ($($filesToScan.Count) files)"
    } else {
      Write-Host "No staged files found; falling back to full project scan."
      $All = $true
    }
  } else {
    $All = $true
  }

  if ($All) {
    if ($hasGit) {
      $tracked = @(git ls-files 2>$null | Where-Object { $_ -and $_.Trim().Length -gt 0 })
      $untracked = @(git ls-files --others --exclude-standard 2>$null | Where-Object { $_ -and $_.Trim().Length -gt 0 })
      $filesToScan = @($tracked + $untracked | Select-Object -Unique)
    } else {
      $filesToScan = @(
        Get-ChildItem -Recurse -File -Force |
          Where-Object {
            $_.FullName -notmatch '\\(target|\.git|dist|release-assets)\\'
          } |
          ForEach-Object {
            $_.FullName.Substring($root.Length + 1) -replace '\\', '/'
          }
      )
    }
    Write-Host "Security check mode: ALL ($($filesToScan.Count) files)"
  }

  $violations = New-Object System.Collections.Generic.List[string]

  # 1. Forbidden file paths
  $forbiddenPathRules = @(
    @{ Name = "Machine-local Cargo config"; Regex = '(^|/)\.cargo/config\.toml$' },
    @{ Name = "Env secret file"; Regex = '(^|/)\.env($|\.)' },
    @{ Name = "Local IDE/agent config"; Regex = '(^|/)(\.cursor|\.agent|\.claude)/' },
    @{ Name = "Compiled binary/symbol"; Regex = '\.(exe|pdb|old\.exe|dll|so|dylib)$' },
    @{ Name = "Database/runtime state"; Regex = '\.sqlite(-wal|-shm)?$' },
    @{ Name = "Private key/certificate file"; Regex = '\.(pem|key|pfx|p12|jks)$' },
    @{ Name = "Portable marker/data"; Regex = '(^|/)portable\.txt$|(^|/)data/' },
    @{ Name = "Excluded research folder"; Regex = '(^|/)takebests_from_opensource/' }
  )

  foreach ($rel in $filesToScan) {
    $norm = $rel -replace '\\', '/'
    foreach ($rule in $forbiddenPathRules) {
      if ($norm -match $rule.Regex) {
        $violations.Add("[PATH] ${norm}: $($rule.Name)")
      }
    }
  }

  # 2. Content patterns (secrets, PII, local user paths, private LAN IPs)
  $contentRules = @(
    @{ Name = "Windows user profile path"; Regex = '(?i)C:\\Users\\[^\\.\s`"''\)]+' },
    @{ Name = "macOS/Linux home path"; Regex = '(?i)/(Users|home)/[A-Za-z0-9._-]+/' },
    @{ Name = "Private key block"; Regex = '-----BEGIN [A-Z ]{0,24}PRIVATE KEY-----' },
    @{ Name = "Personal email address"; Regex = '(?i)[A-Za-z0-9._%+-]+@(gmail|hotmail|outlook|yahoo|icloud|proton(mail)?|yandex)\.[A-Za-z]{2,}' },
    @{ Name = "Private LAN IPv4"; Regex = '\b(192\.168\.\d{1,3}\.\d{1,3}|10\.\d{1,3}\.\d{1,3}\.\d{1,3}|172\.(1[6-9]|2\d|3[01])\.\d{1,3}\.\d{1,3})\b' },
    @{ Name = "API token or cloud key"; Regex = '\b(ghp_[A-Za-z0-9]{20,}|gho_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|AIza[0-9A-Za-z_-]{20,}|AKIA[0-9A-Z]{16}|sk-(proj|live)-[A-Za-z0-9_-]{16,}|xox[baprs]-[A-Za-z0-9-]{16,}|glpat-[A-Za-z0-9_-]{20,}|npm_[A-Za-z0-9]{20,})\b' }
  )

  $binaryExt = '\.(png|ico|jpg|jpeg|gif|webp|woff|woff2|ttf|otf|exe|dll|pdb|zip|xpi|sqlite|lock)$'
  $allowList = @(
    'C:\Users\...',
    'C:\Users\Test\',
    'users.noreply.github.com',
    'my-download-manager@local',
    'my-download-manager@aey-dev.github.io',
    '@example.com',
    '@ornek.com',
    'Bearer super-secret-token'
  )

  foreach ($rel in $filesToScan) {
    $norm = $rel -replace '\\', '/'
    if ($norm -eq 'scripts/security-check.ps1') { continue }
    if ($norm -match $binaryExt) { continue }

    $lines = $null
    if ($stagedMode) {
      # Inspect exact staged index blob, not working tree.
      $blob = git show ":$norm" 2>$null
      if ($LASTEXITCODE -ne 0 -or $null -eq $blob) { continue }
      $lines = @($blob)
    } else {
      if (-not (Test-Path -LiteralPath $rel -PathType Leaf)) { continue }
      $lines = [System.IO.File]::ReadLines((Resolve-Path -LiteralPath $rel).Path)
    }

    $lineNo = 0
    foreach ($line in $lines) {
      $lineNo++
      $skipLine = $false
      foreach ($allow in $allowList) {
        if ($line.Contains($allow)) {
          $skipLine = $true
          break
        }
      }
      if ($skipLine) { continue }

      foreach ($rule in $contentRules) {
        if ($line -match $rule.Regex) {
          $preview = $line.Trim()
          if ($preview.Length -gt 120) { $preview = $preview.Substring(0, 120) + "..." }
          $violations.Add("[CONTENT] ${norm}:${lineNo}: $($rule.Name) -> $preview")
        }
      }
    }
  }

  # 3. Git email privacy check
  if (-not $SkipGitEmailCheck -and $hasGit) {
    $email = (git config user.email 2>$null)
    if ($email) {
      $email = $email.Trim()
      if ($email -notmatch '@users\.noreply\.github\.com$') {
        $violations.Add("[GIT] user.email '$email' is not a GitHub noreply address. Set: git config --local user.email `"<id>+<user>@users.noreply.github.com`"")
      }
    } else {
      $violations.Add("[GIT] user.email is not configured. Set a GitHub noreply address before committing.")
    }
  }

  if ($violations.Count -gt 0) {
    Write-Host ""
    Write-Host "SECURITY CHECK FAILED ($($violations.Count) issue(s)):" -ForegroundColor Red
    foreach ($v in $violations) {
      Write-Host "  - $v" -ForegroundColor Red
    }
    exit 1
  }

  Write-Host "SECURITY CHECK PASSED ($($filesToScan.Count) files verified, 0 issues)." -ForegroundColor Green
  exit 0
} finally {
  Pop-Location
}
