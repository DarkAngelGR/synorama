# Builds the download: a program without this PC's folder names in it, zipped with the licences.
$ErrorActionPreference = 'Stop'
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$env:USERPROFILE\.cargo" }
# The last match wins, so the widest folder comes first.
$env:CARGO_ENCODED_RUSTFLAGS = @(
    '-Ctarget-feature=+crt-static'
    "--remap-path-prefix=$env:USERPROFILE=home"
    "--remap-path-prefix=$cargoHome=cargo"
    "--remap-path-prefix=$PSScriptRoot=app"
) -join [char]0x1f
cargo build --release --manifest-path "$PSScriptRoot\Cargo.toml"
if ($LASTEXITCODE) { throw 'the build failed' }
$program = "$PSScriptRoot\target\release\synorama.exe"
$text = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes($program))
foreach ($name in $env:USERNAME, 'VCRUNTIME140') {
    if ($text.IndexOf($name, [StringComparison]::OrdinalIgnoreCase) -ge 0) { throw "the program mentions $name" }
}
$zip = "$PSScriptRoot\target\synorama.zip"
Compress-Archive -Force -DestinationPath $zip -Path $program, "$PSScriptRoot\..\LICENSE", "$PSScriptRoot\..\THIRD-PARTY.md"
"$((Get-FileHash $zip).Hash.ToLower())  synorama.zip"
