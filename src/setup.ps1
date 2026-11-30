$ErrorActionPreference = 'Stop'
$root = $env:UT99_SETUP_ROOT
$destination = Join-Path $root 'GOTY'
$curl = Join-Path $env:SystemRoot 'System32\curl.exe'
$tar = Join-Path $env:SystemRoot 'System32\tar.exe'

function Get-VerifiedArchive($path, $sha256, $urls) {
    if ((Test-Path -LiteralPath $path -PathType Leaf) -and (Get-FileHash -LiteralPath $path).Hash -eq $sha256) { return }
    $partial = "$path.partial"
    foreach ($url in $urls) {
        & $curl --fail --location --proto '=https' --proto-redir '=https' --connect-timeout 20 --max-time 900 --retry 1 --output $partial $url
        if ($LASTEXITCODE -eq 0 -and (Get-FileHash -LiteralPath $partial).Hash -eq $sha256) {
            Move-Item -LiteralPath $partial -Destination $path -Force
            return
        }
    }
    throw "Download failed or did not match its checksum: $path"
}

$lock = New-Object System.Threading.Mutex($false, 'Local\UT99Rust.GotySetup')
try {
    try { $null = $lock.WaitOne() } catch [System.Threading.AbandonedMutexException] { }
    if (Test-Path -LiteralPath (Join-Path $destination '.ready')) { exit 0 }
    if (Test-Path -LiteralPath $destination) { throw "Installation directory already exists: $destination" }
    $null = New-Item -ItemType Directory -Path $root -Force
    $iso = Join-Path $root 'UT_GOTY_CD1.iso'
    $music = Join-Path $root 'libopenmpt.zip'
    Write-Host 'Downloading Unreal Tournament GOTY data...'
    Get-VerifiedArchive $iso 'E184984CA88F001C5DDD52035D76CD64E266E26C74975161B5ED72366C74704F' @(
        'https://files.oldunreal.net/UT_GOTY_CD1.ISO',
        'https://files2.oldunreal.net/UT_GOTY_CD1.ISO',
        'https://archive.org/download/ut-goty/UT_GOTY_CD1.iso'
    )
    Write-Host 'Downloading the music decoder...'
    Get-VerifiedArchive $music '52481CA47D5386616ADABD8048D0E7161F8ABEF9063AFC9B241DACA1E00251DB' @(
        'https://lib.openmpt.org/files/libopenmpt/dev/libopenmpt-0.8.10+release.dev.windows.vs2022.zip'
    )

    $stage = Join-Path $root ('install-' + [Guid]::NewGuid().ToString('N'))
    $null = New-Item -ItemType Directory -Path $stage
    try {
        Write-Host 'Extracting game data...'
        & $tar -xf $iso -C $stage Maps Music Sounds System Textures
        if ($LASTEXITCODE -ne 0) { throw 'Could not extract the GOTY disc.' }
        & $tar -xf $music -C $stage 'bin/amd64/' 'LICENSE.txt' 'Licenses/'
        if ($LASTEXITCODE -ne 0) { throw 'Could not extract the music decoder.' }
        Get-ChildItem -LiteralPath (Join-Path $stage 'bin/amd64') -Filter '*.dll' -File |
            Move-Item -Destination $stage
        Rename-Item -LiteralPath (Join-Path $stage 'LICENSE.txt') -NewName 'libopenmpt-LICENSE.txt'

        Write-Host 'Preparing the maps...'
        $maps = Join-Path $stage 'Maps'
        Push-Location -LiteralPath (Join-Path $stage 'System')
        try {
            foreach ($map in Get-ChildItem -LiteralPath $maps -Filter '*.unr.uz' -File) {
                $name = [IO.Path]::GetFileNameWithoutExtension($map.Name)
                & '.\UCC.exe' decompress ('..\Maps\' + $map.Name) -nohomedir -nosound *> (Join-Path $root 'unpack.log')
                if ($LASTEXITCODE -ne 0 -or -not (Test-Path -LiteralPath $name -PathType Leaf)) {
                    throw "Could not unpack $name. See unpack.log."
                }
                Move-Item -LiteralPath $name -Destination $maps
                Remove-Item -LiteralPath $map.FullName
            }
        } finally { Pop-Location }
        foreach ($file in @('Maps/DM-Deck16][.unr', 'Maps/CityIntro.unr', 'System/Botpack.u', 'libopenmpt.dll')) {
            if (-not (Test-Path -LiteralPath (Join-Path $stage $file) -PathType Leaf)) { throw "Missing installed file: $file" }
        }
        New-Item -ItemType File -Path (Join-Path $stage '.ready') | Out-Null
        Move-Item -LiteralPath $stage -Destination $destination
        Remove-Item -LiteralPath $iso, $music -ErrorAction SilentlyContinue
    } finally {
        if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue }
    }
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
} finally { $lock.Dispose() }
