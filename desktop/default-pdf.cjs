const { execFile } = require('node:child_process');
const { randomUUID } = require('node:crypto');
const { mkdir, readFile, rename, rm, writeFile } = require('node:fs/promises');
const { homedir } = require('node:os');
const { dirname, isAbsolute, join, normalize } = require('node:path');
const { promisify } = require('node:util');
const { desktopName: installedDesktopId } = require('../package.json');

const run = promisify(execFile);
const appImageDesktopId = 'pdfsee-appimage.desktop';
const pdfMimeType = 'application/pdf';

function appImageDesktopEntry() {
  const appImage = process.env.APPIMAGE;
  if (!appImage || !isAbsolute(appImage) || /[\r\n]/.test(appImage)) return null;
  const dataHome = process.env.XDG_DATA_HOME;
  // Exec quoting and desktop-entry string escaping are separate layers.
  const command = appImage.replace(/[%\\`"$]/g, char => char === '%' ? '%%' : '\\' + char);
  const exec = `Exec="${command.replace(/\\/g, '\\\\')}" %f`;
  return {
    path: join(dataHome && isAbsolute(dataHome) ? dataHome : join(homedir(), '.local/share'),
      'applications', appImageDesktopId),
    contents: ['[Desktop Entry]', 'Type=Application', 'Name=PDFSee (AppImage)', exec,
      'Icon=application-pdf', 'Terminal=false', 'MimeType=application/pdf;', 'Categories=Office;', ''].join('\n')
  };
}

async function registerAppImage(entry) {
  const applications = dirname(entry.path);
  const temporary = join(applications, `.${appImageDesktopId}.${randomUUID()}`);
  await mkdir(applications, { recursive: true });
  try {
    await writeFile(temporary, entry.contents, { flag: 'wx' });
    await rename(temporary, entry.path);
  } finally {
    await rm(temporary, { force: true });
  }
  try {
    await run('update-desktop-database', [applications], { timeout: 5000 });
  } catch {
    // Some desktop environments discover launchers without this optional cache tool.
  }
}

async function setLinuxDefaultPdf() {
  let desktopId = installedDesktopId;
  if (process.env.APPIMAGE) {
    const entry = appImageDesktopEntry();
    if (!entry) return false;
    await registerAppImage(entry);
    desktopId = appImageDesktopId;
  }
  await run('xdg-mime', ['default', desktopId, pdfMimeType], { timeout: 5000 });
  return isDefaultPdfApp();
}

// Ask the Windows Shell for the effective handler, including any per-user choice.
const windowsQuery = `
$ErrorActionPreference = 'Stop'
Add-Type @'
using System.Runtime.InteropServices;
using System.Text;

public static class PdfAssociation {
    [DllImport("shlwapi.dll", CharSet = CharSet.Unicode)]
    private static extern int AssocQueryString(uint flags, uint kind, string association,
        string verb, StringBuilder value, ref uint length);

    public static string Executable() {
        const uint ASSOCSTR_EXECUTABLE = 2;
        uint length = 32768;
        var value = new StringBuilder((int)length);
        return AssocQueryString(0, ASSOCSTR_EXECUTABLE, ".pdf", "open", value, ref length) == 0
            ? value.ToString() : "";
    }
}
'@
[Console]::OutputEncoding = [Text.Encoding]::UTF8
[PdfAssociation]::Executable()
`;

async function macAssociation(command) {
  const helper = join(process.resourcesPath, 'pdfsee-default-pdf');
  const bundle = dirname(dirname(dirname(process.execPath)));
  const { stdout } = await run(helper, [command, bundle], command === 'get' ? { timeout: 5000 } : {});
  return stdout.trim() === 'default';
}

async function isDefaultPdfApp() {
  if (process.platform === 'darwin') return macAssociation('get');
  if (process.platform === 'linux') {
    const { stdout } = await run('xdg-mime', ['query', 'default', pdfMimeType], { timeout: 5000 });
    if (!process.env.APPIMAGE) return stdout.trim() === installedDesktopId;
    if (stdout.trim() !== appImageDesktopId) return false;
    const entry = appImageDesktopEntry();
    if (!entry) return false;
    try {
      return await readFile(entry.path, 'utf8') === entry.contents;
    } catch (error) {
      if (error.code === 'ENOENT') return false;
      throw error;
    }
  }
  const powershell = join(process.env.SystemRoot || 'C:\\Windows', 'System32', 'WindowsPowerShell', 'v1.0', 'powershell.exe');
  const { stdout } = await run(powershell, [
    '-NoProfile', '-NonInteractive', '-Command', windowsQuery
  ], { windowsHide: true, timeout: 10000 });
  return normalize(stdout.trim()).toLowerCase() === normalize(process.execPath).toLowerCase();
}

async function windowsDefaultSettings() {
  const settings = 'ms-settings:defaultapps';
  const reg = join(process.env.SystemRoot || 'C:\\Windows', 'System32', 'reg.exe');
  for (const [hive, parameter] of [['HKCU', 'registeredAppUser'], ['HKLM', 'registeredAppMachine']]) {
    try {
      await run(reg, ['query', `${hive}\\Software\\RegisteredApplications`, '/v', 'PDFSee'],
        { windowsHide: true, timeout: 2000 });
      return `${settings}?${parameter}=PDFSee`;
    } catch {
      // Continue to the other install scope, then fall back to the general settings page.
    }
  }
  return settings;
}

module.exports = { isDefaultPdfApp, macAssociation, windowsDefaultSettings, setLinuxDefaultPdf };
