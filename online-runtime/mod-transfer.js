"use strict";
const fs = require("node:fs");
const path = require("node:path");
const crypto = require("node:crypto");
const { spawn } = require("node:child_process");
const { Transform, Readable } = require("node:stream");
const { pipeline } = require("node:stream/promises");

const MAX_BYTES = 512 * 1024 * 1024;
const NAME_RE = /^[A-Za-z0-9_. ()!\[\]-]{1,80}$/;
function validModFolder(name) {
  return typeof name === "string" && NAME_RE.test(name) &&
    name !== "." && name !== ".." && !name.startsWith(".online-stage-");
}
async function hashFile(file) {
  const hash = crypto.createHash("sha256");
  for await (const chunk of fs.createReadStream(file)) hash.update(chunk);
  return hash.digest("hex");
}
function runPowerShell(script, env, progress) {
  return new Promise((resolve, reject) => {
    const encoded = Buffer.from(script, "utf16le").toString("base64");
    const child = spawn("powershell.exe", ["-NoLogo", "-NoProfile", "-NonInteractive",
      "-ExecutionPolicy", "Bypass", "-EncodedCommand", encoded],
      { windowsHide: true, env: { ...process.env, ...env }, stdio: ["ignore", "pipe", "pipe"] });
    let out = "", err = "";
    child.stdout.setEncoding("utf8");
    child.stdout.on("data", chunk => {
      out += chunk;
      const lines = out.split(/\r?\n/); out = lines.pop() || "";
      for (const line of lines) {
        const match = /^PROGRESS:(\d+)$/.exec(line.trim());
        if (match && progress) progress(Math.min(100, Number(match[1])));
      }
    });
    child.stderr.setEncoding("utf8");
    child.stderr.on("data", chunk => { err = (err + chunk).slice(-12000); });
    child.once("error", reject);
    child.once("close", code => code === 0 ? resolve() :
      reject(new Error((err || out || "PowerShell operation failed").trim())));
  });
}
async function hashDirectory(root) {
  const digest = crypto.createHash("sha256");
  async function walk(dir) {
    const entries = (await fs.promises.readdir(dir, { withFileTypes: true }))
      .sort((a, b) => a.name.localeCompare(b.name));
    for (const entry of entries) {
      const full = path.join(dir, entry.name);
      if (entry.isSymbolicLink()) throw new Error("El mod contiene enlaces simbólicos; transmisión cancelada.");
      if (entry.isDirectory()) {
        await walk(full);
      } else if (entry.isFile()) {
        const relative = path.relative(root, full).split(path.sep).join("/");
        const stat = await fs.promises.stat(full);
        digest.update(relative + "\0" + stat.size + "\0");
        digest.update(await hashFile(full));
        digest.update("\0");
      }
    }
  }
  await walk(root);
  return digest.digest("hex");
}

async function scanMod(source) {
  const root = await fs.promises.realpath(source);
  let size = 0, count = 0;
  async function walk(dir) {
    for (const entry of await fs.promises.readdir(dir, { withFileTypes: true })) {
      const full = path.join(dir, entry.name);
      if (entry.isSymbolicLink()) throw new Error("El mod contiene enlaces simbólicos; transmisión cancelada.");
      if (entry.isDirectory()) await walk(full);
      else if (entry.isFile()) {
        size += (await fs.promises.stat(full)).size;
        count++;
        if (size > MAX_BYTES) throw new Error("El mod supera el límite de 512 MB.");
        if (count > 20000) throw new Error("El mod contiene demasiados archivos.");
      } else throw new Error("El mod contiene un tipo de archivo no compatible.");
    }
  }
  await walk(root);
  if (!count) throw new Error("La carpeta del mod está vacía.");
  return { root, size, count };
}

class ModTransferManager {
  constructor({ appRoot, emit = () => {}, log = () => {} }) {
    this.appRoot = path.resolve(appRoot);
    this.modsDir = path.join(this.appRoot, "mods");
    this.tempDir = path.join(this.appRoot, "save", "online_mod_transfers");
    this.emit = emit;
    this.log = log;
    this.archives = new Map();
    this.attachedServers = new WeakSet();
    this.debugFile = path.join(this.tempDir, "mod-transfer-debug.log");
  }

  debug(stage, details = {}) {
    const line = JSON.stringify({ time: new Date().toISOString(), stage, ...details });
    try {
      fs.mkdirSync(this.tempDir, { recursive: true });
      fs.appendFileSync(this.debugFile, line + "\r\n", "utf8");
    } catch (_) {}
    this.log("[MOD-DEBUG] " + line);
  }

  attachHttpServer(server) {
    if (!server || this.attachedServers.has(server)) {
      this.debug("http.attach.skipped", { reason: "server already attached" });
      return;
    }
    this.attachedServers.add(server);
    this.debug("http.attach", { requestListenersBefore: server.listenerCount("request") });
    server.prependListener("request", (req, res) => {
      let pathname = "";
      try { pathname = new URL(req.url || "/", "http://localhost").pathname; } catch (_) {}
      const match = /^\/__rust_engine_mod\/([a-f0-9]{48})$/.exec(pathname);
      if (!match) return;
      if (req.method !== "GET") { res.writeHead(405, { Allow: "GET" }).end(); return; }
      const item = this.archives.get(match[1]);
      this.debug("http.request", { method: req.method, token: match[1], found: !!item, expired: !!item && item.expires < Date.now(), used: !!item?.used });
      if (!item || item.expires < Date.now() || item.used) { this.debug("http.reject", { status: 404, token: match[1] }); res.writeHead(404).end("Transfer expired."); return; }
      item.used = true;
      res.writeHead(200, {
        "Content-Type": "application/zip", "Content-Length": String(item.size),
        "Content-Disposition": 'attachment; filename="mod-transfer.zip"',
        "Cache-Control": "no-store", "X-Content-Type-Options": "nosniff"
      });
      this.debug("http.response.start", { token: match[1], size: item.size, file: item.file });
      const stream = fs.createReadStream(item.file);
      let streamedBytes = 0;
      stream.on("data", chunk => { streamedBytes += chunk.length; });
      stream.once("open", () => this.debug("http.stream.open", { token: match[1] }));
      stream.once("end", () => this.debug("http.stream.end", { token: match[1], streamedBytes, expectedBytes: item.size }));
      stream.on("error", error => {
        this.debug("http.stream.error", { token: match[1], streamedBytes, message: error.message, code: error.code || null });
        if (!res.destroyed) res.destroy(error);
      });
      res.once("finish", () => {
        this.debug("http.response.finish", { token: match[1], statusCode: res.statusCode, streamedBytes, expectedBytes: item.size });
        this.archives.delete(match[1]);
        fs.promises.rm(item.file, { force: true }).catch(() => {});
      });
      res.once("close", () => {
        const completed = res.writableFinished;
        this.debug("http.response.close", { token: match[1], completed, streamedBytes, expectedBytes: item.size });
        if (!completed && this.archives.get(match[1]) === item) item.used = false;
        if (!completed && !stream.destroyed) stream.destroy();
      });
      stream.once("close", () => this.debug("http.stream.close", { token: match[1], streamedBytes, expectedBytes: item.size }));
      stream.pipe(res);
    });
  }

  async prepare(folder, publicAddress, room, displayName, kind = "mod", metadata = {}) {
    const skinTransfer = kind === "skin";
    const stageTransfer = kind === "stage";
    const startEvent = skinTransfer ? "room:skinTransferStart" : stageTransfer ? "room:stageTransferStart" : "room:modTransferStart";
    const offerEvent = skinTransfer ? "room:skinModOffer" : stageTransfer ? "room:stageOffer" : "room:modOffer";
    const progressEvent = skinTransfer ? "skinModProgress" : stageTransfer ? "stageTransferProgress" : "modProgress";
    const startedEvent = skinTransfer ? "skinModTransferStarted" : stageTransfer ? "stageTransferStarted" : "modTransferStarted";
    const packedEvent = skinTransfer ? "skinModPacked" : stageTransfer ? "stageModPacked" : "modPacked";
    for (const [token, item] of this.archives) {
      if (item.expires < Date.now()) {
        this.archives.delete(token);
        fs.promises.rm(item.file, { force: true }).catch(() => {});
      }
    }
    if (!room) throw new Error("No hay una sala conectada.");
    if (!validModFolder(folder)) throw new Error("Nombre de carpeta de mod no válido.");
    await fs.promises.mkdir(this.modsDir, { recursive: true });
    const modsRoot = await fs.promises.realpath(this.modsDir);
    const source = await fs.promises.realpath(path.join(this.modsDir, folder));
    if (!source.startsWith(modsRoot + path.sep)) throw new Error("El mod seleccionado está fuera de mods/.");
    await fs.promises.mkdir(this.tempDir, { recursive: true });
    const transferId = crypto.randomBytes(16).toString("hex");
    const archive = path.join(this.tempDir, transferId + ".zip");
    const script = String.raw`
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
$root=[IO.Path]::GetFullPath($env:MOD_SOURCE).TrimEnd([char]92)
$files=@(Get-ChildItem -LiteralPath $root -Recurse -File -Force | Where-Object { ($_.Attributes -band [IO.FileAttributes]::ReparsePoint) -eq 0 })
$total=[double](($files | Measure-Object -Property Length -Sum).Sum); $done=[double]0; $last=-1
if($files.Count -eq 0){throw 'Empty mod folder.'}
$stream=[IO.File]::Open($env:MOD_ARCHIVE,[IO.FileMode]::CreateNew,[IO.FileAccess]::ReadWrite,[IO.FileShare]::None)
$zip=[IO.Compression.ZipArchive]::new($stream,[IO.Compression.ZipArchiveMode]::Create,$false)
try {
 foreach($file in $files){
  $rel=$file.FullName.Substring($root.Length).TrimStart([char]92,[char]47) -replace '\\','/'
  $entry=$zip.CreateEntry($rel,[IO.Compression.CompressionLevel]::Optimal)
  $input=[IO.File]::OpenRead($file.FullName); $output=$entry.Open()
  try {
   $buffer=New-Object byte[] (1024*1024)
   while(($n=$input.Read($buffer,0,$buffer.Length)) -gt 0){
    $output.Write($buffer,0,$n); $done += $n
    $pct=if($total -gt 0){[int][Math]::Floor($done/$total*100)}else{100}
    if($pct -gt $last){Write-Output ('PROGRESS:'+[Math]::Min(100,$pct));$last=$pct}
   }
  } finally {$output.Dispose();$input.Dispose()}
 }
} finally {$zip.Dispose()}
`;
    try {
      room.send(startEvent, { transferId, folder, ...metadata });
      this.emit(startedEvent, { transferId, folder, stage: displayName || folder });
      this.emit(progressEvent, { stage: "PACKING", folder, progress: 0 });
      this.debug("prepare.scan.start", { transferId, folder, source, archive });
      const scanned = await scanMod(source);
      this.debug("prepare.scan.ok", { transferId, folder, files: scanned.count, sourceBytes: scanned.size });
      await runPowerShell(script, { MOD_SOURCE: scanned.root, MOD_ARCHIVE: archive },
        progress => this.emit(progressEvent, { stage: "PACKING", folder, progress }));
      const stat = await fs.promises.stat(archive);
      this.debug("prepare.zip.created", { transferId, folder, zipBytes: stat.size });
      const sha256 = await hashFile(archive);
      const contentHash = await hashDirectory(scanned.root);
      this.debug("prepare.zip.hashed", { transferId, folder, sha256 });
      const token = crypto.randomBytes(24).toString("hex");
      const base = new URL(String(publicAddress).replace(/^wss:/i, "https:").replace(/^ws:/i, "http:"));
      base.pathname = base.pathname.replace(/\/+$/, "") + "/__rust_engine_mod/" + token;
      base.search = ""; base.hash = "";
      this.archives.set(token, { file: archive, size: stat.size, sha256, expires: Date.now() + 900000, used: false });
      this.debug("prepare.url.ready", { transferId, folder, url: base.toString(), token, zipBytes: stat.size, sha256, publicAddress: String(publicAddress) });
      room.send(offerEvent, {
        transferId, folder, displayName: String(displayName || folder).slice(0, 100),
        url: base.toString(), sha256, contentHash, size: stat.size, ...metadata
      });
      this.debug("prepare.offer.sent", { transferId, folder, url: base.toString(), zipBytes: stat.size });
      this.emit(packedEvent, { folder, size: stat.size, sha256, contentHash, stage: displayName || folder });
      this.log("Mod ZIP expuesto: " + folder);
    } catch (error) {
      this.debug("prepare.failed", { transferId, folder, message: error?.message || String(error), stack: error?.stack || "" });
      await fs.promises.rm(archive, { force: true }).catch(() => {});
      try { room.send(skinTransfer ? "room:skinTransferCancel" : stageTransfer ? "room:stageTransferCancel" : "room:modCancel", { transferId, message: String(error?.message || error).slice(0, 220) }); } catch (_) {}
      throw error;
    }
  }

  progress(room, offer, stage, progress, kind = "mod") {
    const packet = { transferId: offer.transferId, folder: offer.folder, stage, progress };
    const eventName = kind === "skin" ? "skinModProgress" : kind === "stage" ? "stageTransferProgress" : "modProgress";
    const roomEvent = kind === "skin" ? "room:skinModProgress" : kind === "stage" ? "room:stageProgress" : "room:modProgress";
    this.emit(eventName, packet);
    try { room.send(roomEvent, packet); } catch (_) {}
  }

  async receiveOffer(offer, room, kind = "mod") {
    const skinTransfer = kind === "skin";
    const stageTransfer = kind === "stage";
    const installedEvent = skinTransfer ? "room:skinModInstalled" : stageTransfer ? "room:stageInstalled" : "room:modInstalled";
    const failedEvent = skinTransfer ? "room:skinModFailed" : stageTransfer ? "room:stageFailed" : "room:modFailed";
    const progressEvent = skinTransfer ? "skinModProgress" : stageTransfer ? "stageTransferProgress" : "modProgress";
    const localInstalledEvent = skinTransfer ? "skinModInstalledLocal" : stageTransfer ? "stageModInstalledLocal" : "modInstalledLocal";
    if (!offer || !room || !validModFolder(offer.folder) ||
      !/^[a-f0-9]{32}$/.test(String(offer.transferId || "")) ||
      !/^[a-f0-9]{64}$/i.test(String(offer.sha256 || "")) ||
      !/^[a-f0-9]{64}$/i.test(String(offer.contentHash || "")) ||
      !Number.isSafeInteger(offer.size) || offer.size <= 0 || offer.size > MAX_BYTES) {
      throw new Error("Oferta de mod inválida.");
    }
    const url = new URL(offer.url);
    if (url.protocol !== "https:" && url.hostname !== "localhost" && url.hostname !== "127.0.0.1") {
      throw new Error("El enlace del mod debe usar HTTPS.");
    }
    await fs.promises.mkdir(this.tempDir, { recursive: true });
    await fs.promises.mkdir(this.modsDir, { recursive: true });
    this.debug("receive.offer", { transferId: offer.transferId, folder: offer.folder, url: offer.url, expectedBytes: offer.size, sha256: offer.sha256 });
    const archive = path.join(this.tempDir, offer.transferId + "-download.zip");
    const stage = path.join(this.modsDir, ".online-stage-" + offer.transferId);
    const target = path.join(this.modsDir, offer.folder);
    const marker = path.join(this.modsDir, ".rust-engine-online-" + Buffer.from(offer.folder).toString("hex") + ".sha256");
    const markerTemp = path.join(this.modsDir, ".rust-engine-online-" + Buffer.from(offer.folder).toString("hex") + "-" + offer.transferId + ".tmp");
    const oldHash = await fs.promises.readFile(marker, "utf8").catch(() => "");
    const exists = await fs.promises.stat(target).then(() => true, () => false);
    if (exists) {
      if (oldHash.trim().toLowerCase() === offer.sha256.toLowerCase()) {
        room.send(installedEvent, { transferId: offer.transferId, folder: offer.folder });
        this.emit(progressEvent, { stage: "INSTALLED", folder: offer.folder, progress: 100 });
        return;
      }
      const existingHash = await hashDirectory(target).catch(() => "");
      if (existingHash === offer.contentHash.toLowerCase()) {
        room.send(installedEvent, { transferId: offer.transferId, folder: offer.folder });
        this.emit(progressEvent, { stage: "INSTALLED", folder: offer.folder, progress: 100 });
        return;
      }
      throw new Error("Ya existe una carpeta con ese nombre y su contenido es distinto; no se sobrescribió.");
    }
    try {
      this.emit(progressEvent, { stage: "DOWNLOADING", folder: offer.folder, progress: 0 });
      this.debug("download.request.start", { transferId: offer.transferId, url: url.toString() });
      const response = await fetch(url, { signal: AbortSignal.timeout(600000) });
      this.debug("download.response", { transferId: offer.transferId, status: response.status, ok: response.ok, contentLength: response.headers.get("content-length"), contentType: response.headers.get("content-type"), server: response.headers.get("server"), cfRay: response.headers.get("cf-ray") });
      if (!response.ok || !response.body) {
        let bodyPreview = "";
        try { if (response.body) bodyPreview = (await response.text()).slice(0, 6000); } catch (bodyError) { bodyPreview = "No se pudo leer el cuerpo HTTP: " + bodyError.message; }
        this.debug("download.http_error", { transferId: offer.transferId, status: response.status, bodyPreview });
        const cleanPreview = bodyPreview.replace(/\s+/g, " ").slice(0, 500);
        throw new Error("Descarga HTTP " + response.status + (cleanPreview ? ": " + cleanPreview : ""));
      }
      const total = Number(response.headers.get("content-length")) || offer.size;
      let received = 0, milestoneIndex = 0;
      const milestones = [25, 50, 75, 90];
      const meter = new Transform({
        transform: (chunk, _encoding, callback) => {
          received += chunk.length;
          const pct = Math.min(100, Math.floor(received / total * 100));
          while (milestoneIndex < milestones.length && pct >= milestones[milestoneIndex]) {
            this.progress(room, offer, "DOWNLOADING", milestones[milestoneIndex], kind);
            milestoneIndex += 1;
          }
          callback(null, chunk);
        }
      });
      await pipeline(Readable.fromWeb(response.body), meter, fs.createWriteStream(archive, { flags: "wx" }));
      this.debug("download.complete", { transferId: offer.transferId, receivedBytes: received, expectedBytes: offer.size, archive });
      if (received !== offer.size) throw new Error("El tamaño descargado no coincide.");
      const downloadedHash = await hashFile(archive);
      this.debug("download.hash", { transferId: offer.transferId, actual: downloadedHash, expected: offer.sha256 });
      if (downloadedHash.toLowerCase() !== offer.sha256.toLowerCase()) throw new Error("Falló la verificación SHA-256.");
      this.progress(room, offer, "DOWNLOADING", 100, kind);
      this.emit(progressEvent, { stage: "EXTRACTING", folder: offer.folder, progress: 0 });
      const extract = String.raw`
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
$dest=[IO.Path]::GetFullPath($env:MOD_STAGE); [IO.Directory]::CreateDirectory($dest)|Out-Null
$prefix=$dest.TrimEnd([char]92)+[IO.Path]::DirectorySeparatorChar; $zip=[IO.Compression.ZipFile]::OpenRead($env:MOD_ARCHIVE)
try {
 $entries=@($zip.Entries); if($entries.Count -gt 20000){throw 'Demasiadas entradas ZIP.'}
 $total=[double](($entries|Measure-Object -Property Length -Sum).Sum)
 if($total -gt 1073741824){throw 'El ZIP supera 1 GB al extraerse.'}
 $done=[double]0;$last=-1
 foreach($entry in $entries){
  $name=$entry.FullName -replace '\\','/'
  if([string]::IsNullOrWhiteSpace($name) -or $name.StartsWith('/') -or $name -match '^[A-Za-z]:' -or ($name.Split('/') -contains '..') -or ($name.Split('/') -contains '.')){throw ('Ruta ZIP insegura: '+$entry.FullName)}
  if(($entry.ExternalAttributes -shr 16 -band 0xF000) -eq 0xA000){throw 'No se permiten enlaces simbólicos en ZIP.'}
  $target=[IO.Path]::GetFullPath((Join-Path $dest ($name -replace '/', [IO.Path]::DirectorySeparatorChar)))
  if(-not $target.StartsWith($prefix,[StringComparison]::OrdinalIgnoreCase)){throw ('Ruta fuera del destino: '+$entry.FullName)}
  if($entry.FullName.EndsWith('/')){[IO.Directory]::CreateDirectory($target)|Out-Null;continue}
  [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($target))|Out-Null
  $input=$entry.Open();$output=[IO.File]::Open($target,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
  try {
   $buffer=New-Object byte[] (1024*1024)
   while(($n=$input.Read($buffer,0,$buffer.Length)) -gt 0){
    $output.Write($buffer,0,$n);$done += $n
    $pct=if($total -gt 0){[int][Math]::Floor($done/$total*100)}else{100}
    if($pct -gt $last){Write-Output ('PROGRESS:'+[Math]::Min(100,$pct));$last=$pct}
   }
  } finally {$output.Dispose();$input.Dispose()}
 }
} finally {$zip.Dispose()}
`;
      this.debug("extract.start", { transferId: offer.transferId, archive, stage });
      await runPowerShell(extract, { MOD_ARCHIVE: archive, MOD_STAGE: stage }, progress => {
        this.emit(progressEvent, { stage: "EXTRACTING", folder: offer.folder, progress });
        this.progress(room, offer, "EXTRACTING", progress, kind);
      });
      await fs.promises.rename(stage, target);
      this.debug("extract.installed", { transferId: offer.transferId, target });
      await fs.promises.writeFile(markerTemp, offer.sha256 + "\n", { flag: "wx" });
      try {
        await fs.promises.rename(markerTemp, marker);
      } catch (error) {
        if (error?.code !== "EEXIST" && error?.code !== "EPERM") throw error;
        await fs.promises.rm(marker, { force: true });
        await fs.promises.rename(markerTemp, marker);
      }
      room.send(installedEvent, { transferId: offer.transferId, folder: offer.folder });
      this.emit(localInstalledEvent, { folder: offer.folder, transferId: offer.transferId });
    } catch (error) {
      this.debug("receive.failed", { transferId: offer.transferId, folder: offer.folder, message: error?.message || String(error), stack: error?.stack || "" });
      await fs.promises.rm(stage, { recursive: true, force: true }).catch(() => {});
      room.send(failedEvent, { transferId: offer.transferId, folder: offer.folder, message: String(error.message || error).slice(0, 220) });
      throw error;
    } finally {
      await fs.promises.rm(markerTemp, { force: true }).catch(() => {});
      await fs.promises.rm(archive, { force: true }).catch(() => {});
    }
  }

  cleanup() {
    for (const item of this.archives.values()) fs.promises.rm(item.file, { force: true }).catch(() => {});
    this.archives.clear();
  }
}
module.exports = { ModTransferManager, validModFolder };
