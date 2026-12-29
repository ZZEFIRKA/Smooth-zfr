# Run in a clean checkout of the fork. Without -Merge this only fetches and compares.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^v[0-9]+\.[0-9]+\.[0-9]+$')][string]$Tag,
    [switch]$Merge,
    [switch]$Verify
)
$ErrorActionPreference = 'Stop'
Push-Location (Split-Path -Parent $PSScriptRoot)
try {
    $base = Get-Content -LiteralPath 'upstream.lock' -Raw | ConvertFrom-Json
    $repo = 'https://github.com/fursonek/smooth.git'
    $ref = "refs/tags/upstream/$Tag"
    git fetch --no-tags $repo "refs/tags/$Tag$([char]58)$ref"
    if ($LASTEXITCODE) { throw 'Fetch failed or upstream replaced the tag.' }
    $commit = git rev-parse --verify "$ref^{commit}"
    if ($LASTEXITCODE) { throw 'Invalid upstream tag.' }
    git merge-base --is-ancestor $base.commit HEAD
    if ($LASTEXITCODE) { throw 'The recorded base is missing from this checkout.' }
    git merge-base --is-ancestor $base.commit $commit
    if ($LASTEXITCODE) { throw 'Upstream history diverged. Inspect manually.' }
    if ($Verify) {
        if ($Merge -or $base.tag -ne $Tag -or $base.commit -ne $commit) { throw 'Lock mismatch or incompatible arguments.' }
        $release = Get-Content crates/core/src/release.rs -Raw
        if (!$release.Contains('"ZZEFIRKA/Smooth-zfr"') -or $release -notmatch ('UPSTREAM[^=]*=\s*"' + [regex]::Escape($Tag.Substring(1)) + '"')) { throw 'Check fork identity and upstream version.' }
        foreach ($module in 'discord','notebook','resume','spotify','zfr') {
            if (!(Test-Path "crates/shell/src/$module.rs") -or !(Select-String -Quiet -SimpleMatch "mod $module;" crates/shell/src/main.rs)) { throw "Missing $module" }
        }
        foreach ($module in 'files','telegram','inbox','views/phone','channel') {
            if (Test-Path "crates/shell/src/$module.rs") { throw "Private module in public build: $module" }
        }
        Write-Output "Verified $Tag ancestry, lock, fork identity and modules."
        git diff --shortstat $commit HEAD -- crates
        return
    }
    git diff --shortstat $base.commit $commit
    if ($base.commit -ne $commit) {
        $local = @{}
        git diff --name-only $base.commit HEAD | ForEach-Object { $local[$_] = $true }
        $shared = @(git diff --name-only $base.commit $commit | Where-Object { $local.ContainsKey($_) })
        Write-Output "$($shared.Count) paths changed on both sides."
        $preview = @(git merge-tree --write-tree --name-only --no-messages HEAD $commit)
        if ($LASTEXITCODE -gt 1) { throw 'Merge preview failed. Check your Git version.' }
        $conflicts = @($preview | Select-Object -Skip 1)
        Write-Output "$($conflicts.Count) predicted conflicts."
        $conflicts | Select-Object -First 30
        if ($conflicts.Count -gt 30) { Write-Output "Full list: git merge-tree --write-tree --name-only --no-messages HEAD $commit" }
    }
    if (!$Merge -or $base.commit -eq $commit) { return }
    if (git status --porcelain) { throw 'Commit or stash local work first.' }
    git switch -c "integration/smooth-$Tag"
    if ($LASTEXITCODE) { throw 'Could not create an integration branch.' }
    git -c rerere.enabled=true -c rerere.autoupdate=false -c merge.conflictStyle=zdiff3 merge --no-ff --no-commit $commit
    if ($LASTEXITCODE) { throw 'Resolve the merge on this branch or use git merge --abort.' }
    Write-Output "Review the merge before committing. Update upstream.lock to $Tag ($commit), release.rs and release notes."
} finally {
    Pop-Location
}
