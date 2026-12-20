#Requires -Version 7.5
# Treat event fields as data. Never print the PR body or the contents of a flagged file.
function Assert-PullRequestRecord([hashtable]$PullRequest) {
    if ($PullRequest.head.ref -cnotmatch '^codex/.+') {
        throw 'Use a codex/* branch.'
    }
    if ($PullRequest.title -cnotmatch '^(build|chore|ci|docs|feat|fix|perf|refactor|revert|style|test)(\([^)]+\))?!?: \S') {
        throw 'Use a Conventional Commit title, for example docs(spec): clarify approval expiry'
    }
    $body = ([string]$PullRequest.body -replace '\r', '') -replace '(?s)<!--.*?-->', ''
    if ($body -notmatch '(?m)^Closes #[1-9][0-9]*[ \t]*$') {
        throw 'Include a line with Closes # followed by the issue number.'
    }
    foreach ($heading in '改动', '验收', '回退') {
        $section = [regex]::Match($body, "(?ms)^## $heading[ \t]*\n(.*?)(?=^## |\z)")
        if ([string]::IsNullOrWhiteSpace($section.Groups[1].Value)) {
            throw "Fill in the section titled ## $heading."
        }
    }
}

function Test-PrivatePath([string]$Path) {
    if ($Path -match '(^|/)\.(aws|ssh|codex|pi)(/|$)') { return $true }
    if ($Path -match '\.jsonl$' -and $Path -cnotmatch '^contracts/examples/[^/]+\.jsonl$') { return $true }
    $leaf = ($Path -split '/')[-1]
    if ($leaf -ceq '.env.example') { return $false }
    return $leaf -match '^(\.env(\..*)?|\.npmrc|auth\.json|credentials.*|id_(rsa|ed25519).*|.*\.(pem|key|pfx|p12|log|db(-.*)?|sqlite3?(-.*)?))$'
}
