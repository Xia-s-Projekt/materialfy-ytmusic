param([Parameter(Mandatory)][string]$Stage, [string]$Archive)
$ErrorActionPreference = 'Stop'
$sdk = Join-Path $env:TEMP ("materialfy-webview-" + [guid]::NewGuid())
New-Item -ItemType Directory $sdk | Out-Null
try {
    if (!$Archive) {
        $Archive = Join-Path $sdk 'sdk.zip'
        Invoke-WebRequest 'https://api.nuget.org/v3-flatcontainer/microsoft.web.webview2/1.0.4370.26/microsoft.web.webview2.1.0.4370.26.nupkg' -OutFile $Archive
    }
    if ((Get-FileHash $Archive).Hash -ne '1C0DACAC84B70109B3FD42F90C53A0BA942ABC3A87590D7A4E0CCD86E4A06CF4') {
        throw 'WebView2 SDK checksum mismatch'
    }
    Expand-Archive $Archive $sdk -Force
    $dest = Join-Path $Stage 'WebView'
    New-Item -ItemType Directory -Force $dest | Out-Null
    Copy-Item "$sdk\LICENSE.txt","$sdk\runtimes\win-x64\native\WebView2Loader.dll" $dest
    $refs = foreach ($part in 'Core','WinForms') {
        $dll = "Microsoft.Web.WebView2.$part.dll"
        Copy-Item "$sdk\lib\net462\$dll" $dest
        "/reference:$dest\$dll"
    }
    $refs += '/reference:System.Web.Extensions.dll'
    $icon = Join-Path (Split-Path $PSScriptRoot -Parent) 'materialfy.ico'
    $extra = @()
    if (Test-Path $icon) { $extra += "/win32icon:$icon" }
    & "$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe" /nologo /target:winexe /platform:x64 @refs @extra "/out:$dest\MusicWindow.exe" "$PSScriptRoot\MusicWindow.cs"
    if ($LASTEXITCODE) { throw 'WebView2 host compilation failed' }
} finally {
    Remove-Item $sdk -Recurse -Force
}
