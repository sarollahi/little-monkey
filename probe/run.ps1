$ErrorActionPreference = "Stop"
New-Item -ItemType Directory -Force C:\probe\bin, C:\probe\work, C:\probe\home, C:\probe\private, C:\probe\share | Out-Null
& "$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe" /nologo /platform:x64 /unsafe /out:C:\probe\bin\probe.exe probe\probe.cs
if ($LASTEXITCODE -ne 0) { throw "csc failed" }
$env:PROBE_PW = "Lm-" + [guid]::NewGuid().ToString("N") + "-A1"
New-LocalUser -Name probeacct -Password (ConvertTo-SecureString $env:PROBE_PW -AsPlainText -Force) | Out-Null
Add-LocalGroupMember -Group Users -Member probeacct
$sid = (Get-LocalUser probeacct).SID.Value
"a secret" | Set-Content C:\probe\private\secret.txt; "shared" | Set-Content C:\probe\share\share.txt
icacls C:\probe\private /inheritance:r /grant "*S-1-5-32-544:(OI)(CI)F" | Out-Null
icacls C:\probe\work /grant "*${sid}:(OI)(CI)F" | Out-Null
icacls C:\probe\home /grant "*${sid}:(OI)(CI)F" | Out-Null
New-SmbShare -Name probeshare -Path C:\probe\share -ReadAccess Everyone | Out-Null
node -v; git --version; [Environment]::OSVersion.VersionString
Write-Host "=== ACLs"; C:\probe\bin\probe.exe acls
Write-Host "=== no filter"; C:\probe\bin\probe.exe as probeacct tools
Write-Host "=== filter for the account"; C:\probe\bin\probe.exe block $sid
C:\probe\bin\probe.exe as probeacct net
exit 0
