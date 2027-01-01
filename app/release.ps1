# Builds the download: one program, without this PC's folder names in it, and its checksum.
$ErrorActionPreference = 'Stop'
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$env:USERPROFILE\.cargo" }
# The last match wins, so the widest folder comes first.
$env:CARGO_ENCODED_RUSTFLAGS = @(
    '-Ctarget-feature=+crt-static'
    "--remap-path-prefix=$env:USERPROFILE=home"
    "--remap-path-prefix=$cargoHome=cargo"
    "--remap-path-prefix=$PSScriptRoot=app"
) -join [char]0x1f
if (!(Get-Command cargo -ErrorAction SilentlyContinue)) { throw 'cargo was not found' }
# Cargo writes its progress where errors go; only its exit code counts.
$ErrorActionPreference = 'Continue'
cargo build --release --locked --manifest-path "$PSScriptRoot\Cargo.toml"
if ($LASTEXITCODE) { throw 'the build failed' }
$ErrorActionPreference = 'Stop'
$program = "$PSScriptRoot\target\release\synorama.exe"
$text = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes($program))
foreach ($name in $env:USERNAME, 'VCRUNTIME140') {
    if ($text.IndexOf($name, [StringComparison]::OrdinalIgnoreCase) -ge 0) { throw "the program mentions $name" }
}
$folder = "$PSScriptRoot\target\download"
New-Item -ItemType Directory -Force $folder | Out-Null
Copy-Item -Force $program $folder
$hash = (Get-FileHash "$folder\synorama.exe").Hash.ToLower()
[IO.File]::WriteAllText("$folder\synorama.exe.sha256", "$hash  synorama.exe`n")
$hash
