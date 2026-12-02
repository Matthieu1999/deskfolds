<#
.SYNOPSIS
Publishes the version in Cargo.toml as a GitHub release: builds, checks, signs, tags, uploads.

.DESCRIPTION
The same steps for each of the owner's Windows tools (ShojiScreens, Corelume, deskfolds): only
the "This tool" part differs. Run it from an up-to-date main.
1. It checks that main is clean and the same as on GitHub, and that the version is new there.
2. It builds the release without the paths of this PC, and checks that the exe holds none.
3. It builds the installer and signs it with the release key (scripts\sign-release.ps1).
4. On GitHub, it creates the annotated tag v<version> on that commit, publishes the release with
   the installer and its .sig (the app looks for exactly these), and creates the branch
   release/<version>. Nothing is pushed from here: the commit passed the pre-push checks on its
   way to main.

.EXAMPLE
.\scripts\release.ps1 -Pfx D:\keys\release.pfx -Notes D:\notes\deskfolds-1.0.1.md
#>
param(
    [Parameter(Mandatory = $true)] [string]$Pfx,
    # The release notes, in Markdown, outside the repository: main must stay clean.
    [Parameter(Mandatory = $true)] [string]$Notes,
    # Asked for when not given.
    [Security.SecureString]$Password,
    # Builds, checks and signs, without the checks on main and without publishing.
    [switch]$DryRun
)
$ErrorActionPreference = 'Stop'
$Pfx = (Resolve-Path $Pfx).Path
$Notes = (Resolve-Path $Notes).Path
$repo = Split-Path $PSScriptRoot -Parent
Set-Location $repo

function Invoke-Step([string]$Name, [scriptblock]$Command) {
    # Tools write their progress to stderr: only their exit code tells a failure. A blank stderr
    # line would print as the name of its exception type, so print the message itself.
    $ErrorActionPreference = 'Continue'
    & $Command 2>&1 | ForEach-Object { if ($_ -is [Management.Automation.ErrorRecord]) { $_.Exception.Message } else { "$_" } }
    if ($LASTEXITCODE -ne 0) { throw "$Name failed." }
}

# --- This tool -----------------------------------------------------------------------------------
$name = 'deskfolds'
$version = ([regex]::Match((Get-Content Cargo.toml -Raw), '(?m)^version = "([^"]+)"')).Groups[1].Value
$title = "deskfolds $version"
$exe = 'target\release\deskfolds.exe'
$installer = "target\installer\deskfolds-Setup-$version.exe"

function Build-Exe { Invoke-Step 'The release build' { cargo build --release --locked } }

function Build-Installer {
    $iscc = @("$env:LOCALAPPDATA\Programs", ${env:ProgramFiles(x86)}, $env:ProgramFiles) |
        ForEach-Object { Join-Path $_ 'Inno Setup 6\ISCC.exe' } | Where-Object { Test-Path $_ } | Select-Object -First 1
    if (-not $iscc) { throw 'Inno Setup 6 is not installed.' }
    Invoke-Step 'The installer' { & $iscc -Qp installer\deskfolds.iss }
}

# What else the exe must be: it runs without the Visual C++ runtime DLLs, and loads DLLs from
# System32 only (DependentLoadFlags 0x800, set in build.rs).
function Test-ToolExe([byte[]]$b) {
    if ([Text.Encoding]::ASCII.GetString($b).ToLowerInvariant() -match 'vcruntime|api-ms-win-crt-') {
        'it needs the Visual C++ runtime DLLs'
    }
    $pe = [BitConverter]::ToInt32($b, 0x3C)
    $opt = $pe + 24
    $sections = $opt + [BitConverter]::ToUInt16($b, $pe + 20)
    $loadConfig = [BitConverter]::ToUInt32($b, $opt + 192)
    $flags = $null
    for ($i = 0; $i -lt [BitConverter]::ToUInt16($b, $pe + 6); $i++) {
        $s = $sections + 40 * $i
        $size = [BitConverter]::ToUInt32($b, $s + 8); $va = [BitConverter]::ToUInt32($b, $s + 12); $raw = [BitConverter]::ToUInt32($b, $s + 20)
        if ($loadConfig -ge $va -and $loadConfig -lt $va + $size) { $flags = [BitConverter]::ToUInt16($b, $loadConfig - $va + $raw + 0x4E) }
    }
    if ($flags -ne 0x800) { "DependentLoadFlags is $flags, not 0x800" }
}

# Files the release carries besides the installer and its signature: its SHA-256, which deskfolds
# 1.0.0 checks its update against instead of a signature.
function Get-Assets {
    $hash = (Get-FileHash $installer -Algorithm SHA256).Hash.ToLowerInvariant()
    [IO.File]::WriteAllText("$((Resolve-Path $installer).Path).sha256", "$hash  $(Split-Path $installer -Leaf)`n")
    "$installer.sha256"
}
# -------------------------------------------------------------------------------------------------

$tag = "v$version"
if (-not $DryRun) {
    if ((git branch --show-current) -ne 'main') { throw 'Release from main.' }
    if (git status --porcelain) { throw 'Commit or stash your changes first.' }
    Invoke-Step 'git fetch' { git fetch --quiet origin }
    $head = git rev-parse HEAD
    if ($head -ne (git rev-parse origin/main)) { throw 'main is not the same as on GitHub: pull or push first.' }
    if (git ls-remote --tags origin "refs/tags/$tag") { throw "$tag is already published." }
    if (git ls-remote --heads origin "refs/heads/release/$version") { throw "The branch release/$version already exists." }
}

# This PC's paths stay out of the exe: Cargo's folder and the repository become short names.
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$env:USERPROFILE\.cargo" }
# shortcut: this variable splits on spaces, so a path with a space is refused; use CARGO_ENCODED_RUSTFLAGS if one ever has one.
if ("$cargoHome$repo".Contains(' ')) { throw "Paths with spaces are not supported: $cargoHome, $repo." }
$env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = "--remap-path-prefix=$cargoHome=cargo --remap-path-prefix=$repo=$name"

# The exe must hold no path or name of this PC. Its text is read both as ASCII and as UTF-16, the
# two forms paths are kept in.
function Test-Exe([string]$Path) {
    $b = [IO.File]::ReadAllBytes((Resolve-Path $Path).Path)
    $texts = @([Text.Encoding]::ASCII.GetString($b), [Text.Encoding]::Unicode.GetString($b), [Text.Encoding]::Unicode.GetString($b, 1, $b.Length - 1)) |
        ForEach-Object { $_.ToLowerInvariant() }
    $machine = @(':\users\', $repo, $cargoHome, $env:COMPUTERNAME) | Where-Object { $_ } | ForEach-Object { $_.ToLowerInvariant() }
    $problems = @(foreach ($m in $machine) { if ($texts | Where-Object { $_.Contains($m) }) { "it contains '$m', a path or name of this PC" } })
    $problems += @(Test-ToolExe $b)
    if ($problems) { throw ("$Path`: " + ($problems -join '; ') + '.') }
    "$Path`: $($b.Length) bytes, no path or name of this PC."
}

Build-Exe
Test-Exe $exe
Build-Installer
& "$PSScriptRoot\sign-release.ps1" -Installer $installer -Pfx $Pfx -Password $Password
$files = @($installer, "$installer.sig") + @(Get-Assets)

if ($DryRun) {
    "Dry run: $($files -join ', ') are ready; nothing was published."
    return
}
# On GitHub, on the commit that passed the checks. The tagger is the git identity of this
# repository, so that GitHub does not put another address of the account in a public tag.
$tagger = @('-f', "tagger[name]=$(git config user.name)", '-f', "tagger[email]=$(git config user.email)")
$tagObject = gh api 'repos/{owner}/{repo}/git/tags' -f "tag=$tag" -f "message=$title" -f "object=$head" -f type=commit @tagger --jq .sha
if ($LASTEXITCODE -ne 0 -or -not $tagObject) { throw 'The tag failed.' }
Invoke-Step 'The tag' { gh api 'repos/{owner}/{repo}/git/refs' -f "ref=refs/tags/$tag" -f "sha=$tagObject" --silent }
# The notes go through a file: PowerShell 5.1 drops the quotes inside an argument.
Invoke-Step 'The release' { gh release create $tag @files --verify-tag --title $title --notes-file $Notes }
Invoke-Step 'The release branch' { gh api 'repos/{owner}/{repo}/git/refs' -f "ref=refs/heads/release/$version" -f "sha=$head" --silent }
Invoke-Step 'git fetch' { git fetch --quiet origin --tags }
"Published $tag, and the branch release/$version."
