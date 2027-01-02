param([string] $Tag = '')

$ErrorActionPreference = 'Stop'
$metadata = cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) { throw 'Could not read Cargo package metadata' }
$version = ($metadata.packages | Where-Object name -eq 'riot-mobile-2fa-rs').version
if (-not $version) { throw 'Missing Cargo package version' }

# Manual artifact builds leave Tag empty, even when the selected ref is a tag.
if ($Tag -ne '') {
    if ($Tag -cne "v$version") { throw "Expected tag v$version for this checkout" }
    $commit = git rev-parse --verify "refs/tags/${Tag}^{commit}"
    if ($LASTEXITCODE -ne 0) { throw "Missing tag $Tag" }
    $head = git rev-parse --verify HEAD
    if ($LASTEXITCODE -ne 0 -or $commit -ne $head) { throw "Tag $Tag does not match the build commit" }
}
$version
