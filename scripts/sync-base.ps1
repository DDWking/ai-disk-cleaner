<#
.SYNOPSIS
    Sync upstream branches and verify that the current development branch is not drifting on a stale main base.
.DESCRIPTION
    Read-only by default (except git fetch --all --prune). Pass -UpdateMain to fast-forward local 'main'
    when you are on another branch or on 'main' with a clean worktree.
#>
[CmdletBinding()]
param(
    [switch]$UpdateMain
)

$ErrorActionPreference = 'Stop'

$repoRoot = (git -C $PSScriptRoot rev-parse --show-toplevel).Trim()
if (-not $repoRoot) {
    throw "Not inside a git repository."
}

Push-Location $repoRoot
try {
    # Ensure full remote branch tracking (never stuck in --single-branch mode).
    $fetches = @(git config --get-all remote.origin.fetch)
    if ($fetches -notcontains '+refs/heads/*:refs/remotes/origin/*') {
        Write-Host "[sync-base] Fixing remote.origin.fetch to track all remote branches..." -ForegroundColor Yellow
        git config remote.origin.fetch '+refs/heads/*:refs/remotes/origin/*'
    }

    Write-Host "[sync-base] Fetching all remotes with --prune..." -ForegroundColor Cyan
    git fetch --all --prune

    $currentBranch = (git rev-parse --abbrev-ref HEAD).Trim()
    $headSha = (git rev-parse --short HEAD).Trim()
    $originMainSha = (git rev-parse --short origin/main).Trim()

    Write-Host ""
    Write-Host "Current Branch : $currentBranch ($headSha)"
    Write-Host "origin/main    : $originMainSha"

    if (git show-ref --verify --quiet refs/remotes/origin/ddw-develop) {
        $ddwSha = (git rev-parse --short origin/ddw-develop).Trim()
        $ddwCounts = (git rev-list --left-right --count origin/main...origin/ddw-develop).Trim() -split '\s+'
        Write-Host "origin/ddw-dev : $ddwSha (main ahead: $($ddwCounts[0]), ddw-develop ahead: $($ddwCounts[1]))"
    }

    $counts = (git rev-list --left-right --count "origin/main...$currentBranch").Trim() -split '\s+'
    $behindMain = [int]$counts[0]
    $aheadMain = [int]$counts[1]

    Write-Host "vs origin/main : ahead $aheadMain / behind $behindMain"

    if ($behindMain -gt 0) {
        Write-Host ""
        Write-Host "[WARNING] '$currentBranch' is BEHIND origin/main by $behindMain commit(s)!" -ForegroundColor Yellow
        Write-Host "Upstream commits on origin/main not in ${currentBranch}:" -ForegroundColor Yellow
        git log --oneline "$currentBranch..origin/main"
        Write-Host ""
        Write-Host "Recommended actions:" -ForegroundColor Cyan
        Write-Host "  - Mode A (v4 mainline): inspect above commits and 'git cherry-pick <sha>' only needed fixes."
        Write-Host "  - Mode B (sync merge) : run 'git merge origin/main' before starting new phase work."
    }
    else {
        Write-Host "[OK] '$currentBranch' contains all latest commits from origin/main." -ForegroundColor Green
    }

    if ($UpdateMain) {
        if ($currentBranch -eq 'main') {
            git merge --ff-only origin/main
        }
        else {
            git fetch origin main:main
        }
        Write-Host "[OK] Local 'main' fast-forwarded to origin/main ($originMainSha)." -ForegroundColor Green
    }
}
finally {
    Pop-Location
}
