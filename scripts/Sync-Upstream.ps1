# Run in a clean checkout of the fork. Without -Merge this only fetches and compares.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^v[0-9]+\.[0-9]+\.[0-9]+$')][string]$Tag,
    [switch]$Merge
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
    git diff --stat $base.commit $commit
    if (!$Merge -or $base.commit -eq $commit) { return }
    if (git status --porcelain) { throw 'Commit or stash local work first.' }
    git switch -c "integration/smooth-$Tag"
    if ($LASTEXITCODE) { throw 'Could not create an integration branch.' }
    git -c merge.conflictStyle=zdiff3 merge --no-ff --no-commit $commit
    if ($LASTEXITCODE) { throw 'Resolve the merge on this branch or use git merge --abort.' }
    Write-Output "Review the merge before committing. Update upstream.lock to $Tag ($commit), release.rs and release notes."
} finally {
    Pop-Location
}
