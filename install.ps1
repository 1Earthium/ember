$ErrorActionPreference = "Stop"
$firefox = @("$env:ProgramFiles\Mozilla Firefox\firefox.exe",
  "${env:ProgramFiles(x86)}\Mozilla Firefox\firefox.exe",
  "$env:LOCALAPPDATA\Mozilla Firefox\firefox.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $firefox) { Write-Host "Firefox not found. Install it from https://www.mozilla.org/firefox then run again."; exit 1 }

$dir = "$env:LOCALAPPDATA\EmberBrowser"
$prof = "$dir\profile"
New-Item -ItemType Directory -Force "$prof\chrome" | Out-Null
Copy-Item "$PSScriptRoot\chrome\*" "$prof\chrome" -Force
Copy-Item "$PSScriptRoot\home.html" $dir -Force
$home_url = ([System.Uri]"$dir\home.html").AbsoluteUri

@"
user_pref("toolkit.legacyUserProfileCustomizations.stylesheets", true);
user_pref("browser.startup.homepage", "$home_url");
user_pref("browser.startup.page", 1);
user_pref("browser.tabs.inTitlebar", 1);
user_pref("sidebar.revamp", false);
user_pref("sidebar.verticalTabs", false);
user_pref("browser.theme.toolbar-theme", 0);
user_pref("browser.theme.content-theme", 0);
user_pref("browser.shell.checkDefaultBrowser", false);
user_pref("browser.aboutwelcome.enabled", false);
"@ | Set-Content "$prof\user.js" -Encoding ASCII

$s = (New-Object -ComObject WScript.Shell).CreateShortcut("$([Environment]::GetFolderPath('Desktop'))\Ember Browser.lnk")
$s.TargetPath = $firefox
$s.Arguments = "-no-remote -profile `"$prof`""
$s.Save()
Write-Host "Done. Open 'Ember Browser' from your desktop."
