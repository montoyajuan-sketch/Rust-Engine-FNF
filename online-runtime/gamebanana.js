"use strict";

const fs = require("node:fs");
const path = require("node:path");
const { spawn } = require("node:child_process");
const { Transform, Readable } = require("node:stream");
const { pipeline } = require("node:stream/promises");

const MAX_DOWNLOAD = 512 * 1024 * 1024;
const MAX_EXTRACTED = 1024 * 1024 * 1024;
const MAX_ENTRIES = 20000;

function runPowerShell(script, env, onProgress) {
  return new Promise((resolve, reject) => {
    const encoded = Buffer.from(script, "utf16le").toString("base64");
    const child = spawn("powershell.exe", [
      "-NoLogo", "-NoProfile", "-NonInteractive",
      "-ExecutionPolicy", "Bypass", "-EncodedCommand", encoded
    ], {
      windowsHide: true,
      env: { ...process.env, ...env },
      stdio: ["ignore", "pipe", "pipe"]
    });
    let output = "";
    let stderr = "";
    child.stdout.setEncoding("utf8");
    child.stdout.on("data", chunk => {
      output += chunk;
      const lines = output.split(/\r?\n/);
      output = lines.pop() || "";
      for (const line of lines) {
        const match = /^PROGRESS:(\d+)$/.exec(line.trim());
        if (match && onProgress) onProgress(Math.min(100, Number(match[1])));
      }
    });
    child.stderr.setEncoding("utf8");
    child.stderr.on("data", chunk => { stderr = (stderr + chunk).slice(-12000); });
    child.once("error", reject);
    child.once("close", code => {
      if (code === 0) resolve();
      else reject(new Error((stderr || output || "Falló la extracción del ZIP.").trim()));
    });
  });
}

function folderName(name, id) {
  let safe = String(name || "GameBanana Mod")
    .replace(/[<>:"/\\|?*\x00-\x1F]/g, "_")
    .replace(/[. ]+$/g, "")
    .replace(/\s+/g, " ")
    .trim()
    .slice(0, 56);
  if (!safe || safe === "." || safe === "..") safe = "GameBanana Mod";
  return safe + " - GB" + id;
}

class GameBananaDownloader {
  constructor({ appRoot, emit = () => {}, log = () => {} }) {
    this.modsDir = path.join(path.resolve(appRoot), "mods");
    this.tempDir = path.join(path.resolve(appRoot), "save", "gamebanana");
    this.emit = emit;
    this.log = log;
    this.busy = false;
  }

  async search(query, page) {
    const pageNumber = Math.max(1, Math.min(999, Math.floor(Number(page) || 1)));
    const url = new URL("https://gamebanana.com/apiv11/Game/8694/Subfeed");
    url.searchParams.set("_nPage", String(pageNumber));
    url.searchParams.set("_sSort", "default");
    url.searchParams.set("_csvModelInclusions", "Mod");
    const text = String(query || "").trim().slice(0, 100);
    if (text) url.searchParams.set("_sName", text);

    const response = await fetch(url, { signal: AbortSignal.timeout(30000) });
    if (!response.ok) throw new Error("GameBanana respondió HTTP " + response.status + ".");
    const body = await response.json();
    if (body && body._sErrorCode) throw new Error(String(body._sErrorMessage || body._sErrorCode));

    const results = (Array.isArray(body && body._aRecords) ? body._aRecords : [])
      .filter(item => item && item._sModelName === "Mod" &&
        (!item._aGame || !item._aGame._idRow || Number(item._aGame._idRow) === 8694))
      .slice(0, 15)
      .map(item => {
        const image = item._aPreviewMedia && Array.isArray(item._aPreviewMedia._aImages)
          ? item._aPreviewMedia._aImages[0] : null;
        return {
          id: String(item._idRow || ""),
          name: String(item._sName || "Mod sin nombre").slice(0, 120),
          url: String(item._sProfileUrl || ""),
          category: String(item._aRootCategory && item._aRootCategory._sName || ""),
          likes: Number(item._nLikeCount || 0),
          thumbnail: image && image._sBaseUrl
            ? String(image._sBaseUrl).replace(/\/+$/, "") + "/" + String(image._sFile220 || image._sFile || "")
            : ""
        };
      })
      .filter(item => /^\d{1,10}$/.test(item.id));

    return { page: pageNumber, query: text, results };
  }

  async download(modId) {
    const id = String(modId || "");
    if (!/^\d{1,10}$/.test(id)) throw new Error("ID de GameBanana no válido.");
    if (this.busy) throw new Error("Ya hay una descarga de GameBanana en curso.");
    this.busy = true;

    let archive = "";
    let stage = "";
    try {
      await fs.promises.mkdir(this.modsDir, { recursive: true });
      await fs.promises.mkdir(this.tempDir, { recursive: true });
      this.emit("gamebananaDownloadProgress", { stage: "INFO", progress: 0, name: "GameBanana #" + id });

      const api = new URL("https://api.gamebanana.com/Core/Item/Data");
      api.searchParams.set("itemtype", "Mod");
      api.searchParams.set("itemid", id);
      api.searchParams.set("fields", "name,description,Files().aFiles(),Url().sDownloadUrl(),Game().name,Trash().bIsTrashed(),Withhold().bIsWithheld(),RootCategory().name,downloads,likes,screenshots");
      const infoResponse = await fetch(api, { signal: AbortSignal.timeout(30000) });
      if (!infoResponse.ok) throw new Error("No se pudo consultar el mod (HTTP " + infoResponse.status + ").");
      const info = await infoResponse.json();
      if (!Array.isArray(info) || info.length < 11) throw new Error("GameBanana devolvió información incompleta.");
      const name = String(info[0] || ("GameBanana " + id)).slice(0, 120);
      if (info[5] || info[6]) throw new Error("Este mod fue eliminado o retirado de GameBanana.");

      const files = info[2] && typeof info[2] === "object" ? Object.values(info[2]) : [];
      const candidates = files.filter(file =>
        file &&
        /\.zip$/i.test(String(file._sFile || "")) &&
        String(file._sClamAvResult || "").toLowerCase() === "clean" &&
        !file._bContainsExe &&
        /^https:\/\/gamebanana\.com\//i.test(String(file._sDownloadUrl || ""))
      ).sort((a, b) => Number(b._nDownloadCount || 0) - Number(a._nDownloadCount || 0));

      if (!candidates.length) {
        throw new Error("No hay un ZIP limpio y compatible para instalar automáticamente. Abre https://gamebanana.com/mods/" + id);
      }

      const selected = candidates[0];
      const fileUrl = new URL(String(selected._sDownloadUrl));
      if (fileUrl.protocol !== "https:" || fileUrl.hostname !== "gamebanana.com") {
        throw new Error("GameBanana proporcionó un enlace de descarga no permitido.");
      }

      const response = await fetch(fileUrl, { signal: AbortSignal.timeout(600000), redirect: "follow" });
      if (!response.ok || !response.body) throw new Error("La descarga respondió HTTP " + response.status + ".");
      const finalUrl = new URL(response.url);
      if (finalUrl.protocol !== "https:" ||
          !(finalUrl.hostname === "gamebanana.com" || finalUrl.hostname.endsWith(".gamebanana.com"))) {
        throw new Error("La descarga fue redirigida fuera de los servidores de GameBanana.");
      }
      const announced = Number(response.headers.get("content-length")) || 0;
      if (announced > MAX_DOWNLOAD) throw new Error("El ZIP supera el límite de 512 MB.");

      archive = path.join(this.tempDir, "gb-" + id + "-" + Date.now() + ".zip");
      let received = 0;
      let lastProgress = 0;
      const meter = new Transform({
        transform: (chunk, encoding, callback) => {
          received += chunk.length;
          if (received > MAX_DOWNLOAD) return callback(new Error("El ZIP supera el límite de 512 MB."));
          const progress = announced > 0
            ? Math.min(95, Math.floor(received / announced * 95))
            : Math.min(90, Math.floor(received / (20 * 1024 * 1024) * 90));
          if (progress >= lastProgress + 5) {
            lastProgress = progress;
            this.emit("gamebananaDownloadProgress", { stage: "DOWNLOADING", progress, name });
          }
          callback(null, chunk);
        }
      });
      await pipeline(Readable.fromWeb(response.body), meter, fs.createWriteStream(archive, { flags: "wx" }));
      if (received < 100) throw new Error("El archivo descargado está vacío o incompleto.");

      const baseName = folderName(name, id);
      let folder = baseName;
      let target = path.join(this.modsDir, folder);
      let suffix = 2;
      while (await fs.promises.stat(target).then(() => true, () => false)) {
        folder = baseName.slice(0, 72) + "-" + suffix++;
        target = path.join(this.modsDir, folder);
        if (suffix > 50) throw new Error("Ya existe una carpeta para este mod.");
      }
      stage = path.join(this.modsDir, ".online-stage-gamebanana-" + id + "-" + Date.now());

      const script = [
        "$ErrorActionPreference='Stop'",
        "Add-Type -AssemblyName System.IO.Compression",
        "Add-Type -AssemblyName System.IO.Compression.FileSystem",
        "$dest=[IO.Path]::GetFullPath($env:GB_STAGE)",
        "[IO.Directory]::CreateDirectory($dest)|Out-Null",
        "$prefix=$dest.TrimEnd([char]92)+[IO.Path]::DirectorySeparatorChar",
        "$zip=[IO.Compression.ZipFile]::OpenRead($env:GB_ARCHIVE)",
        "try {",
        " $entries=@($zip.Entries)",
        " if($entries.Count -eq 0 -or $entries.Count -gt " + MAX_ENTRIES + "){throw 'El ZIP está vacío o tiene demasiados archivos.'}",
        " $total=[double](($entries|Measure-Object -Property Length -Sum).Sum)",
        " if($total -gt " + MAX_EXTRACTED + "){throw 'El ZIP supera 1 GB al extraerse.'}",
        " $done=[double]0;$last=-1;$files=0",
        " foreach($entry in $entries){",
        "  $name=$entry.FullName -replace '\\\\','/'",
        "  if([string]::IsNullOrWhiteSpace($name) -or $name.StartsWith('/') -or $name -match '^[A-Za-z]:' -or ($name.Split('/') -contains '..') -or ($name.Split('/') -contains '.')){throw ('Ruta ZIP insegura: '+$entry.FullName)}",
        "  if(($entry.ExternalAttributes -shr 16 -band 0xF000) -eq 0xA000){throw 'No se permiten enlaces simbólicos.'}",
        "  $target=[IO.Path]::GetFullPath((Join-Path $dest ($name -replace '/', [IO.Path]::DirectorySeparatorChar)))",
        "  if(-not $target.StartsWith($prefix,[StringComparison]::OrdinalIgnoreCase)){throw ('Ruta fuera del destino: '+$entry.FullName)}",
        "  if($entry.FullName -match '(?i)\.(exe|dll|msi|bat|cmd|ps1|com|scr|vbs)$'){throw ('Archivo ejecutable rechazado: '+$entry.FullName)}",
        "  if($entry.FullName.EndsWith('/')){[IO.Directory]::CreateDirectory($target)|Out-Null;continue}",
        "  [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($target))|Out-Null",
        "  $input=$entry.Open();$output=[IO.File]::Open($target,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)",
        "  try {",
        "   $buffer=New-Object byte[] (1024*1024)",
        "   while(($n=$input.Read($buffer,0,$buffer.Length)) -gt 0){",
        "    $output.Write($buffer,0,$n);$done += $n",
        "    $pct=if($total -gt 0){[int][Math]::Floor($done/$total*100)}else{100}",
        "    if($pct -gt $last){Write-Output ('PROGRESS:'+ [Math]::Min(100,$pct));$last=$pct}",
        "   }",
        "   $files++",
        "  } finally {$output.Dispose();$input.Dispose()}",
        " }",
        " if($files -eq 0){throw 'El ZIP no contiene archivos instalables.'}",
        "} finally {$zip.Dispose()}"
      ].join("\n");

      this.emit("gamebananaDownloadProgress", { stage: "EXTRACTING", progress: 0, name });
      await runPowerShell(script, { GB_ARCHIVE: archive, GB_STAGE: stage }, progress => {
        this.emit("gamebananaDownloadProgress", { stage: "EXTRACTING", progress, name });
      });
      // Most GameBanana uploads wrap the actual mod in one directory.
      const rootEntries = await fs.promises.readdir(stage, { withFileTypes: true });
      if (rootEntries.length === 1 && rootEntries[0].isDirectory()) {
        const wrapper = path.join(stage, rootEntries[0].name);
        const unwrapped = stage + ".unwrapped";
        await fs.promises.rename(wrapper, unwrapped);
        await fs.promises.rm(stage, { recursive: true, force: true });
        await fs.promises.rename(unwrapped, stage);
      }
      await fs.promises.rename(stage, target);
      stage = "";
      await fs.promises.rm(archive, { force: true });
      archive = "";
      this.emit("gamebananaDownloadComplete", { id, name, folder });
      this.log("GameBanana mod installed: " + name + " -> mods/" + folder);
      return { id, name, folder };
    } catch (error) {
      const message = String(error && error.message || error).slice(0, 500);
      this.emit("gamebananaDownloadError", { id, message });
      throw error;
    } finally {
      if (archive) await fs.promises.rm(archive, { force: true }).catch(() => {});
      if (stage) await fs.promises.rm(stage, { recursive: true, force: true }).catch(() => {});
      this.busy = false;
    }
  }
}

module.exports = { GameBananaDownloader };
