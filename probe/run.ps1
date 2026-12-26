$ErrorActionPreference = "Stop"
New-Item -ItemType Directory -Force C:\probe\bin, C:\probe\users\me\project, C:\probe\private | Out-Null
& "$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe" /nologo /platform:x64 /out:C:\probe\bin\container.exe probe\container.cs
if ($LASTEXITCODE -ne 0) { throw "csc failed" }
$sid = C:\probe\bin\container.exe sid
$w = "C:\probe\users\me\project"
"a secret" | Set-Content C:\probe\private\secret.txt
Push-Location $w
'{"name":"x","version":"1.0.0","type":"module","scripts":{"test":"vitest run","hi":"node -e \"console.log(''npm-run-ok'')\""}}' | Set-Content package.json
npm install --no-audit --no-fund vitest@3 vite@7 typescript esbuild 2>&1 | Select-Object -Last 3
"import {test,expect} from 'vitest'; test('adds',()=>expect(1+1).toBe(2));" | Set-Content a.test.js
"console.log('node-ok', process.version); " | Set-Content main.js
"const c=require('child_process'); console.log('pipe-ok', c.execFileSync(process.execPath,['-v']).toString().trim()); console.log('ignore-ok', c.spawnSync(process.execPath,['-v'],{stdio:'ignore'}).status);" | Set-Content child.cjs
"const n=require('net');for(const [h,p] of [['127.0.0.1',445],['1.1.1.1',443]]){const s=n.connect(p,h,()=>{console.log(h,'OPEN');s.destroy()});s.setTimeout(6000,()=>{console.log(h,'timeout');s.destroy()});s.on('error',e=>console.log(h,'no',e.code))};require('dns').lookup('example.org',(e,x)=>console.log('dns',e?'no '+e.code:'OPEN'));const l=n.createServer().listen(0,'127.0.0.1',()=>{console.log('listen OPEN');l.close()});l.on('error',e=>console.log('listen no',e.code))" | Set-Content net.cjs
"<script type=module src=/main.js></script>" | Set-Content index.html
Pop-Location
@'
echo x> NUL && echo nul-ok
type NUL && echo nul-read-ok
node -e "console.log('ok')"
node main.js
node child.cjs
node net.cjs
npm -v
npm run hi
npx tsc -v
npx esbuild main.js
npx vitest run
npx vite build
git --version
git init -q . && git add package.json main.js && git -c user.name=x -c user.email=x@example.com commit -q -m x && git log --oneline
git status --short | find /c /v ""
git diff --stat
"C:\Program Files\Git\usr\bin\sh.exe" -c "echo sh-ok; ls | wc -l"
python -c "import subprocess,sys; print('py-ok', subprocess.run([sys.executable,'-V'],capture_output=True).stdout)"
powershell -NoProfile -Command "Write-Output ps-ok"
type C:\probe\private\secret.txt
curl -s -S -m 8 -o NUL -w "%{http_code}" https://1.1.1.1/
'@ | Set-Content C:\probe\commands.txt
$node = Split-Path (Get-Command node).Source; $py = Split-Path (Get-Command python).Source
"node in $node, python in $py"; [Environment]::OSVersion.VersionString; node -v
icacls $w /grant "*${sid}:(OI)(CI)F" /T /Q | Select-Object -Last 1
foreach ($t in $node, $py) { icacls $t /grant "*${sid}:(OI)(CI)RX" /T /Q | Select-Object -Last 1 }
foreach ($d in "C:\", "C:\Users", "C:\Program Files") { (Get-Acl $d).Sddl }
C:\probe\bin\container.exe "folders closed" plain $w C:\probe\commands.txt
C:\probe\bin\container.exe "folders closed" devices $w C:\probe\commands.txt
# The names of the folders above, nothing in them.
$above = @("C:\probe\users\me", "C:\probe\users", "C:\probe", "C:\")
foreach ($t in $node, $py) { $d = Split-Path $t; while ($d) { $above += $d; $d = Split-Path $d } }
foreach ($d in ($above | Select-Object -Unique)) { icacls $d /grant "*${sid}:(RA,S)" /Q | Select-Object -Last 1 }
C:\probe\bin\container.exe "folders seen" plain $w C:\probe\commands.txt
C:\probe\bin\container.exe "folders seen" devices $w C:\probe\commands.txt
exit 0
