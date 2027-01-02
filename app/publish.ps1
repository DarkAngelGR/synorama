# Publishes the program GitHub built for a version tag, under the name of whoever runs this.
#   git tag v1.2.3; git push origin v1.2.3; then, once the build is done: app\publish.ps1 v1.2.3
param([Parameter(Mandatory)][ValidatePattern('^v\d+\.\d+\.\d+$')][string]$Tag)
$ErrorActionPreference = 'Stop'
$repo = 'https://api.github.com/repos/DarkAngelGR/synorama'
# The sign-in Git already has. It is never shown.
$answer = "protocol=https`nhost=github.com`nusername=DarkAngelGR`n`n" | git credential fill
$token = ($answer | Where-Object { $_ -like 'password=*' }) -replace '^password='
if (!$token) { throw 'Git is not signed in to GitHub' }
$signed = @{ Authorization = "Bearer $token" }
function Ask($method, $url, $body) {
    $more = @{}
    if ($body) { $more = @{ Body = [Text.Encoding]::UTF8.GetBytes(($body | ConvertTo-Json)); ContentType = 'application/json' } }
    Invoke-RestMethod -Method $method -Uri $url -Headers $signed @more
}

$commit = git rev-parse "$Tag^{commit}"
$run = (Ask GET "$repo/actions/runs?event=push&head_sha=$commit").workflow_runs | Where-Object head_branch -eq $Tag | Select-Object -First 1
if ($run.conclusion -ne 'success') { throw "the build of $Tag has not succeeded: $($run.status) $($run.conclusion)" }
$built = (Ask GET "$repo/actions/runs/$($run.id)/artifacts").artifacts | Where-Object name -eq 'synorama'
$folder = "$PSScriptRoot\target\publish"
New-Item -ItemType Directory -Force $folder | Out-Null
# curl does not pass the sign-in on when GitHub sends it to another server.
"header = `"Authorization: Bearer $token`"" | curl.exe -sSfL --config - -o "$folder\built.zip" $built.archive_download_url
if ($LASTEXITCODE) { throw 'the build could not be downloaded' }
Expand-Archive -Force "$folder\built.zip" $folder
$hash = (Get-FileHash "$folder\synorama.exe").Hash.ToLower()
if (!(Get-Content "$folder\synorama.exe.sha256").StartsWith($hash)) { throw 'the checksum is wrong' }
if (!(Ask GET "$repo/attestations/sha256:$hash").attestations) { throw 'GitHub has not signed for this file' }
$version = (Get-Item "$folder\synorama.exe").VersionInfo.FileVersion
if ("v$version" -ne $Tag) { throw "this is version $version" }

$notes = [IO.File]::ReadAllText("$PSScriptRoot\..\RELEASE.md") + "`nSHA-256 of ``synorama.exe``:`n``$hash```n"
# Everything is ready before the old page, if there is one, makes way.
$old = @((Ask GET "$repo/releases") | ForEach-Object { $_ } | Where-Object tag_name -eq $Tag)
$new = Ask POST "$repo/releases" @{ tag_name = $Tag; name = "Synorama $version"; body = $notes; draft = $true }
foreach ($name in 'synorama.exe', 'synorama.exe.sha256') {
    $place = ($new.upload_url -replace '\{.*') + "?name=$name"
    $null = Invoke-RestMethod -Method POST -Uri $place -Headers $signed -InFile "$folder\$name" -ContentType 'application/octet-stream'
}
foreach ($page in $old) { $null = Ask DELETE "$repo/releases/$($page.id)" }
$done = Ask PATCH "$repo/releases/$($new.id)" @{ draft = $false; make_latest = 'true' }
"$($done.html_url) by $($done.author.login)"
