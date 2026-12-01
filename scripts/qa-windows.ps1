#requires -version 5.1
<#
  HaioGate desktop QA probe (Windows 10).
  Usage:  powershell -ExecutionPolicy Bypass -File C:\qa\qa-windows.ps1
  Writes C:\qa\qa-report.json and prints it. Never prints the access-link password.
#>
param(
  [string]$Exe = 'C:\qa\haio-bypass.exe',
  [string]$StatePath = "$env:USERPROFILE\.haiobypass\state.json"
)

$ErrorActionPreference = 'SilentlyContinue'
$report = [ordered]@{
  generatedAt = (Get-Date).ToString('o')
  computer    = $env:COMPUTERNAME
  user        = $env:USERNAME
}

$os = Get-CimInstance Win32_OperatingSystem
$report.osCaption = $os.Caption
$report.osVersion = $os.Version
$report.osBuild   = $os.BuildNumber
$report.arch      = $env:PROCESSOR_ARCHITECTURE
$report.ramGb     = [math]::Round((Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory / 1GB, 1)

$report.exePresent = Test-Path $Exe
if ($report.exePresent) {
  $report.exeBytes = (Get-Item $Exe).Length
  $report.exeSha256 = (Get-FileHash $Exe -Algorithm SHA256).Hash
  $report.exeMd5    = (Get-FileHash $Exe -Algorithm MD5).Hash
}
$report.webView2Runtime = [bool](Get-ChildItem 'C:\Program Files (x86)\Microsoft\EdgeWebView\Application' -Directory -ErrorAction SilentlyContinue)

# State file: report shape only, never the password.
if (Test-Path $StatePath) {
  try {
    $s = Get-Content $StatePath -Raw | ConvertFrom-Json
    $report.state = [ordered]@{
      enabled        = $s.enabled
      httpProxyPort  = $s.httpProxyPort
      proxyPort      = $s.proxyPort
      server         = $s.gateConfig.server
      serverPort     = $s.gateConfig.port
      sni            = $s.gateConfig.sni
      hasPassword    = [bool]$s.gateConfig.password
      cachedDomains  = @($s.cachedDomains).Count
      bypassDomains  = @($s.bypassDomains).Count
      presetRevision = $s.presetRevision
    }
  } catch { $report.stateError = $_.Exception.Message }
} else {
  $report.state = 'missing'
}

$report.processes = @(Get-Process haio-bypass -ErrorAction SilentlyContinue | Select-Object Id, StartTime)
$listenPorts = 11031..11045
$report.listeners = @(Get-NetTCPConnection -State Listen -ErrorAction SilentlyContinue |
  Where-Object { $listenPorts -contains $_.LocalPort } |
  Select-Object LocalAddress, LocalPort, OwningProcess)

function Http-Code([string]$url) {
  if (-not (Get-Command curl.exe -ErrorAction SilentlyContinue)) { return 'curl-missing' }
  (& curl.exe -s -o NUL -w '%{http_code}' --max-time 20 -x 'http://127.0.0.1:11032' $url) 2>$null
}
$report.proxyHttpGstatic204 = Http-Code 'https://www.gstatic.com/generate_204'
$report.proxyHttpsExample   = Http-Code 'https://example.com/'
$report.proxyHttp204        = Http-Code 'http://www.gstatic.com/generate_204'

$report.diagnosticsFiles = @(Get-ChildItem "$env:USERPROFILE\.haiobypass" -Filter 'diagnostics-*.json' -ErrorAction SilentlyContinue | Select-Object Name, Length, LastWriteTime)

$report.defenderThreats = @(Get-MpThreatDetection -ErrorAction SilentlyContinue |
  Where-Object { $_.Resources -match 'haio-bypass' } |
  Select-Object InitialDetectionTime, ThreatID, Resources)

$path = 'C:\qa\qa-report.json'
$report | ConvertTo-Json -Depth 6 | Set-Content -Path $path -Encoding UTF8
$report | ConvertTo-Json -Depth 6
