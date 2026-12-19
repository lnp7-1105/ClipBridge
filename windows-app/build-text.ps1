# Build the opt-in text client separately from the original sample client.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$work = Join-Path $root '.pilot-ops\winbuild'
$out = Join-Path $work 'out'
$null = New-Item -ItemType Directory -Path $out -Force
$csc = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
Add-Type -AssemblyName System.IO.Compression.FileSystem

function Get-ClipBridgeTool($name, $version, $archive, $hash, $entry) {
    $path = Join-Path $work $archive
    if (!(Test-Path -LiteralPath $path)) {
        Invoke-WebRequest -UseBasicParsing -TimeoutSec 60 -OutFile $path -Uri "https://api.nuget.org/v3-flatcontainer/$name/$version/$name.$version.nupkg"
    }
    if ((Get-FileHash -LiteralPath $path).Hash -ne $hash) { throw "$name hash mismatch" }
    $zip = [IO.Compression.ZipFile]::OpenRead($path)
    try {
        $dest = Join-Path $work ([IO.Path]::GetFileName($entry))
        [IO.Compression.ZipFileExtensions]::ExtractToFile($zip.GetEntry($entry), $dest, $true)
    } finally { $zip.Dispose() }
}
Get-ClipBridgeTool qrcoder 1.6.0 qr.zip d84bffe9decf1fa2b8755610407959f998209029c3b6b95a1b282ceb9983a36f 'lib/net40/QRCoder.dll'
Get-ClipBridgeTool ilrepack 2.0.44 il.zip baa381c5e17130aa80851c4407327725386b0b8d4e91985484b458ef86f63b0c 'tools/ILRepack.exe'
Push-Location $work
try {
    $common = @('/nologo','/codepage:65001','/optimize+','/platform:anycpu',
        '/r:QRCoder.dll,System.Net.Http.dll,System.Security.dll,System.Runtime.Serialization.dll,System.Drawing.dll,System.Windows.Forms.dll',
        (Join-Path $PSScriptRoot 'Client.cs'))
    & $csc /out:Tests.exe @common (Join-Path $PSScriptRoot 'Tests.cs')
    if ($LASTEXITCODE) { throw 'Sample test build failed' }
    & .\Tests.exe
    if ($LASTEXITCODE) { throw 'Sample tests failed' }
    $common = @('/define:TEMPORARY_TEXT') + $common + @( (Join-Path $PSScriptRoot 'App.cs') )
    & $csc /r:System.Web.Extensions.dll /main:ClipBridge.TextTests /out:TextTests.exe @common (Join-Path $PSScriptRoot 'TextTests.cs')
    if ($LASTEXITCODE) { throw 'Text test build failed' }
    & .\TextTests.exe (Join-Path $work 'text-window.png')
    if ($LASTEXITCODE) { throw 'Text tests failed' }
    & $csc /target:winexe /out:ClipBridge-Text.exe "/resource:$PSScriptRoot\QR-License.txt,QR-License.txt" @common
    if ($LASTEXITCODE) { throw 'Text client build failed' }
    & .\ILRepack.exe /out:out\ClipBridge-Text.exe /target:winexe /internalize ClipBridge-Text.exe QRCoder.dll
    if ($LASTEXITCODE) { throw 'Assembly merge failed' }
    Copy-Item -LiteralPath (Join-Path $out 'ClipBridge-Text.exe') -Destination $root -Force
    (Get-FileHash -LiteralPath (Join-Path $root 'ClipBridge-Text.exe')).Hash
} finally { Pop-Location }
