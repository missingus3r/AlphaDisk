// Synthetic demo data for the README screenshots. Everything here is invented: no real files, folders or people.
import type { AppRow, AppStatus, CatTotal, CleanupGroup, EntryRow, FolderPage, HeavyRow, MapNode, MapPage, ProjectRow, VolumeInfo, VolumeStatus } from "../model";

export const GB = 1024 ** 3;
const g = (x: number) => Math.round(x * GB);
const NOW = Date.now() / 1000;
const ago = (days: number) => Math.round(NOW - days * 86400);
export const HOME = "C:\\Users\\usuario";
const U = HOME;

// ------------------------------------------------------------------ the folder tree of C:

interface Node {
  id: number;
  name: string;
  isDir: boolean;
  alloc: number;
  cat: number;
  mtime: number;
  kids: Node[];
  byCat: number[];
  files: number;
  parent?: Node;
  proj?: { markers: string[]; last: number };
  heavy?: { kind: string; hint: string };
}

let nextId = 1;
const blank = (): number[] => Array(10).fill(0);
/** A file, or (`isDir`) a folder summarized as one leaf. `gb` is its size. */
const F = (name: string, gb: number, cat: number, days: number, isDir = false): Node => ({
  id: nextId++,
  name,
  isDir,
  alloc: g(gb),
  cat,
  mtime: ago(days),
  kids: [],
  byCat: blank(),
  files: isDir ? Math.max(2, Math.round(gb * 40)) : 1,
});
const D = (name: string, days: number, ...kids: Node[]): Node => ({ id: nextId++, name, isDir: true, alloc: 0, cat: 9, mtime: ago(days), kids, byCat: blank(), files: 0 });
const P = (name: string, days: number, markers: string[], last: number, ...kids: Node[]): Node => ({ ...D(name, days, ...kids), proj: { markers, last } });

const HEAVY: Record<string, { kind: string; hint: string }> = {
  node_modules: { kind: "nodeModules", hint: "npm install" },
  target: { kind: "target", hint: "cargo build" },
  ".venv": { kind: "venv", hint: "pip install -r requirements.txt" },
  __pycache__: { kind: "pyCache", hint: "python" },
  ".next": { kind: "next", hint: "npm run build" },
  ".gradle": { kind: "gradle", hint: "gradle build" },
  ".pytest_cache": { kind: "pytestCache", hint: "pytest" },
  dist: { kind: "dist", hint: "npm run build" },
  build: { kind: "build", hint: "npm run build" },
};

const proyectos = D(
  "Proyectos",
  2,
  P("tienda-online", 2, [".git", "package.json"], 2, F("node_modules", 1.4, 3, 2, true), F(".next", 0.41, 3, 2, true), F("src", 0.09, 3, 2, true), F(".git", 0.05, 3, 6, true)),
  P("api-pagos", 9, ["Cargo.toml", ".git"], 9, F("target", 4.8, 3, 9, true), F("src", 0.1, 3, 9, true), F(".git", 0.08, 3, 9, true)),
  P("app-movil", 40, ["build.gradle", ".git"], 40, F("build", 1.1, 3, 40, true), F(".gradle", 0.6, 3, 40, true), F("app", 0.3, 3, 40, true)),
  P("analisis-datos", 128, ["pyproject.toml", "requirements.txt"], 128, F(".venv", 2.3, 3, 128, true), F("datos", 3.2, 2, 130, true), F("notebooks", 0.2, 3, 128, true)),
  P("blog-personal", 260, [".git", "package.json"], 260, F("node_modules", 0.38, 3, 260, true), F("content", 0.02, 2, 260, true)),
  P("modelo-prediccion", 21, ["pyproject.toml", ".git"], 21, F(".venv", 6.1, 3, 21, true), F("datasets", 12.0, 2, 30, true), F(".pytest_cache", 0.01, 3, 21, true), F("src", 0.12, 3, 21, true)),
  P("dashboard-ventas", 75, ["package.json", ".git"], 75, F("node_modules", 0.9, 3, 75, true), F("dist", 0.02, 3, 75, true), F("src", 0.05, 3, 75, true)),
  P("bot-inventario", 190, ["requirements.txt"], 190, F(".venv", 0.7, 3, 190, true), F("__pycache__", 0.01, 3, 190, true), F("bot.py", 0.0003, 3, 190)),
);

const usuario = D(
  "usuario",
  0,
  D("Videos", 3, F("Dron 2025", 48.2, 0, 190, true), F("Viajes", 31.4, 0, 300, true), F("Grabaciones de pantalla", 16.9, 0, 5, true), F("Cursos", 15.5, 0, 90, true)),
  proyectos,
  D(
    "Desktop",
    1,
    D("Maquetas", 12, F("Maqueta animada final.mov", 2.8, 0, 12), F("Fuentes", 9.6, 9, 30, true)),
    F("Presentaciones", 6.2, 2, 20, true),
    F("Material de curso", 9.8, 0, 80, true),
    F("Pendientes", 7.6, 9, 4, true),
    F("Presupuesto 2026.xlsx", 0.002, 2, 33),
  ),
  D("Documents", 2, F("Trabajo", 9.4, 2, 2, true), F("Escaneos", 13.6, 1, 200, true), F("Respaldos", 8.0, 7, 120, true)),
  D("Pictures", 9, F("Fotos 2025", 22.4, 1, 60, true), F("Fotos 2024", 13.6, 1, 400, true), F("Capturas de pantalla", 5.0, 1, 3, true)),
  D("Music", 14, F("Biblioteca", 14.2, 0, 100, true), F("Podcasts", 1.8, 0, 14, true)),
  D(
    "Downloads",
    0,
    F("Win11_25H2_Spanish_x64.iso", 6.7, 7, 25),
    F("ubuntu-26.04-desktop-amd64.iso", 6.2, 7, 40),
    F("Cursos descargados", 24.1, 0, 70, true),
    F("Instaladores", 9.3, 5, 55, true),
    F("cuda_12.6_windows.exe", 3.1, 5, 160),
    F("datasets.zip", 4.7, 7, 33),
    F("Varios", 3.9, 9, 5, true),
  ),
  D(
    ".ollama",
    6,
    D(
      "models",
      6,
      F("Llama-3.3-70B-Instruct-Q4_K_M.gguf", 39.6, 4, 62),
      F("qwen2.5-14b-instruct-Q5_K_M.gguf", 9.8, 4, 88),
      F("llama-3.1-8b-instruct-Q4_K_M.gguf", 4.6, 4, 140),
      F("mistral-7b-instruct-v0.3.Q4_K_M.gguf", 4.1, 4, 175),
      F("blobs", 3.9, 4, 62, true),
    ),
  ),
  D(".cache", 6, D("huggingface", 6, D("hub", 6, F("stable-diffusion-xl-base-1.0", 17.6, 4, 100, true), F("whisper-large-v3", 9.8, 4, 120, true), F("sentence-transformers", 6.6, 4, 120, true)))),
  D(
    "AppData",
    0,
    D(
      "Local",
      0,
      D("Docker", 3, D("wsl", 3, F("docker_data.vhdx", 28.4, 6, 0))),
      D("Packages", 3, D("CanonicalGroupLimited.Ubuntu_79rhkp1fndgsc", 3, D("LocalState", 0, F("ext4.vhdx", 24.1, 6, 0)))),
      F("Programs", 4.2, 5, 20, true),
      F("Google", 3.2, 6, 0, true),
      F("Temp", 3.4, 6, 0, true),
      F("npm-cache", 2.1, 6, 12, true),
      F("pip", 1.2, 6, 30, true),
    ),
    D("Roaming", 0, F("Code", 2.4, 6, 0, true), F("Spotify", 3.1, 6, 1, true)),
  ),
);

const windows = D("Windows", 3, F("System32", 17.5, 8, 3, true), F("WinSxS", 9.8, 8, 3, true), F("Installer", 6.1, 8, 40, true), F("SoftwareDistribution", 3.8, 8, 3, true), F("Fonts", 0.5, 8, 200, true), F("Otros", 3.4, 8, 3, true));
const programFiles = D(
  "Program Files",
  20,
  F("Microsoft Visual Studio", 14.3, 5, 90, true),
  F("WindowsApps", 10.6, 5, 3, true),
  F("Docker", 3.4, 5, 3, true),
  F("Blender Foundation", 1.9, 5, 60, true),
  F("Common Files", 1.6, 5, 20, true),
  F("LibreOffice", 1.2, 5, 70, true),
  F("obs-studio", 0.52, 5, 30, true),
  F("Git", 0.35, 5, 30, true),
  F("VideoLAN", 0.21, 5, 150, true),
  F("nodejs", 0.09, 5, 30, true),
  F("7-Zip", 0.003, 5, 300, true),
);
const root = D(
  "C:",
  0,
  D("Users", 0, usuario),
  windows,
  programFiles,
  D("Program Files (x86)", 20, F("Microsoft", 9.2, 5, 5, true), F("Windows Kits", 5.7, 5, 120, true), F("Common Files", 2.1, 5, 120, true)),
  D("ProgramData", 4, F("Microsoft", 3.9, 6, 3, true), F("Package Cache", 2.8, 6, 90, true), F("Docker", 1.3, 6, 3, true)),
  F("pagefile.sys", 16, 8, 0),
  F("hiberfil.sys", 12, 8, 2),
  F("swapfile.sys", 0.25, 8, 0),
  F("$Recycle.Bin", 3.1, 9, 1, true),
  F("Recovery", 1.0, 8, 300, true),
);

const byId = new Map<number, Node>();
function finish(n: Node, parent?: Node, inProj = false): void {
  n.parent = parent;
  byId.set(n.id, n);
  if (inProj && n.isDir && HEAVY[n.name]) n.heavy = HEAVY[n.name];
  if (n.kids.length) {
    n.alloc = 0;
    n.files = 0;
    n.byCat = blank();
    for (const k of n.kids) {
      finish(k, n, !!n.proj);
      n.alloc += k.alloc;
      n.files += k.files;
      for (let i = 0; i < 10; i++) n.byCat[i] += k.byCat[i];
    }
  } else n.byCat[n.cat] = n.alloc;
}
finish(root);

const dominant = (n: Node) => (n.kids.length ? n.byCat.indexOf(Math.max(...n.byCat)) : n.cat);
const pathOf = (n: Node): string => (n.parent ? `${pathOf(n.parent)}\\${n.name}` : n.name);
const dirOf = (n: Node): string => (n.parent ? pathOf(n.parent) : "");
const keyOf = (id: number, vol = 0) => vol * 2 ** 32 + id;
const rowOf = (n: Node): EntryRow => ({
  key: keyOf(n.id),
  id: n.id,
  name: n.name,
  dir: dirOf(n),
  isDir: n.isDir,
  size: Math.round(n.alloc * 0.97),
  alloc: n.alloc,
  mtime: n.mtime,
  cat: dominant(n),
  volume: "C:",
  cloud: false,
  deleted: false,
});

const ROOT_BYCAT = root.byCat;
const TOTAL_ALLOC = root.alloc;

// ------------------------------------------------------------------ volumes and status

const CAPACITY = 1_000_202_039_296;
const NOT_INDEXED = g(4.5);
const FREE = CAPACITY - TOTAL_ALLOC - NOT_INDEXED;
const typeFiles = [2900, 96000, 41000, 520000, 46, 120000, 310000, 2100, 190000, 118000];
const TOTAL_FILES = typeFiles.reduce((a, b) => a + b, 0);

export const VOLUMES: VolumeInfo[] = [
  { letter: "C:", label: "Windows", fs: "NTFS", capacity: CAPACITY, free: FREE, cloud: false, selected: true },
  { letter: "D:", label: "Datos", fs: "NTFS", capacity: 2_000_398_934_016, free: 162_000_000_000, cloud: false, selected: false },
  { letter: "G:", label: "Google Drive", fs: "NTFS", capacity: g(15), free: g(4.2), cloud: true, selected: true },
];

export function statusOf(indexing: boolean): AppStatus {
  const part = indexing ? 0.47 : 1;
  const c: VolumeStatus = {
    letter: "C:",
    mode: "mft",
    phase: indexing ? "scanning" : "ready",
    files: Math.round(TOTAL_FILES * part),
    bytes: Math.round(TOTAL_ALLOC * part),
    byCat: ROOT_BYCAT.map((b) => Math.round(b * part)),
    capacity: CAPACITY,
    free: FREE,
    upToDate: !indexing,
    stale: false,
    error: null,
  };
  const gd: VolumeStatus = {
    letter: "G:",
    mode: "walk",
    phase: "ready",
    files: 18420,
    bytes: g(10.8),
    byCat: [g(6.1), g(2.4), g(1.6), 0, 0, 0, 0, g(0.5), 0, g(0.2)],
    capacity: g(15),
    free: g(4.2),
    upToDate: true,
    stale: false,
    error: null,
  };
  return { elevated: true, firstRun: false, volumes: [c, gd] };
}

// ------------------------------------------------------------------ flat file list (Buscar, Grandes)

const EXT_CAT: Record<string, number> = {
  mp4: 0, mkv: 0, mov: 0, mp3: 0, flac: 0, jpg: 1, png: 1, heic: 1, dng: 1, pdf: 2, docx: 2, xlsx: 2, pptx: 2, txt: 2, rs: 3, ts: 3, py: 3,
  gguf: 4, safetensors: 4, exe: 5, msi: 5, vhdx: 6, db: 6, zip: 7, iso: 7, "7z": 7, sys: 8, dll: 8, bin: 5, tmp: 9,
};
const extOf = (n: string) => (n.includes(".") ? n.slice(n.lastIndexOf(".") + 1).toLowerCase() : "");

type FileSpec = [vol: string, dir: string, name: string, gb: number, days: number];
const hand: FileSpec[] = [
  ["C:", `${U}\\.ollama\\models`, "Llama-3.3-70B-Instruct-Q4_K_M.gguf", 39.6, 62],
  ["C:", `${U}\\AppData\\Local\\Docker\\wsl`, "docker_data.vhdx", 28.4, 0],
  ["C:", `${U}\\AppData\\Local\\Packages\\CanonicalGroupLimited.Ubuntu_79rhkp1fndgsc\\LocalState`, "ext4.vhdx", 24.1, 0],
  ["C:", "C:", "pagefile.sys", 16, 0],
  ["C:", `${U}\\.cache\\huggingface\\hub`, "sdxl-base-1.0.safetensors", 12.9, 100],
  ["C:", "C:", "hiberfil.sys", 12, 2],
  ["C:", `${U}\\.ollama\\models`, "qwen2.5-14b-instruct-Q5_K_M.gguf", 9.8, 88],
  ["C:", `${U}\\Videos\\Viajes`, "Viaje a la costa 2025.mp4", 7.8, 340],
  ["C:", `${U}\\Videos\\Documentales`, "Documental naturaleza 4K.mkv", 6.9, 210],
  ["C:", `${U}\\Downloads`, "Win11_25H2_Spanish_x64.iso", 6.7, 25],
  ["C:", `${U}\\Downloads`, "ubuntu-26.04-desktop-amd64.iso", 6.2, 40],
  ["C:", `${U}\\Videos\\Cursos`, "Curso de fotografía - Módulo 3.mp4", 5.2, 96],
  ["C:", `${U}\\Downloads`, "datasets.zip", 4.7, 33],
  ["C:", `${U}\\.ollama\\models`, "llama-3.1-8b-instruct-Q4_K_M.gguf", 4.6, 140],
  ["C:", `${U}\\Videos\\Grabaciones de pantalla`, "Grabación de pantalla 2026-10-14.mp4", 4.55, 43],
  ["C:", `${U}\\Videos\\Viajes`, "Cumpleaños 2025.mov", 4.3, 300],
  ["C:", `${U}\\.ollama\\models`, "mistral-7b-instruct-v0.3.Q4_K_M.gguf", 4.1, 175],
  ["C:", `${U}\\Videos\\Viajes`, "Carnaval 2026 - toma completa.mp4", 3.9, 270],
  ["C:", `${U}\\Videos\\Dron 2025`, "DJI_0042.MP4", 3.6, 190],
  ["C:", `${U}\\Videos\\Grabaciones de pantalla`, "OBS 2026-11-02 20-31-05.mkv", 3.4, 24],
  ["C:", `${U}\\Downloads`, "cuda_12.6_windows.exe", 3.1, 160],
  ["C:", `${U}\\Desktop\\Maquetas`, "Maqueta animada final.mov", 2.8, 12],
  ["C:", `${U}\\AppData\\Local\\Temp`, "setup-cache-7f3a9c.tmp", 2.2, 3],
  ["C:", "C:\\Program Files\\Docker\\Docker\\resources", "wsl-kernel.bin", 1.9, 5],
  ["C:", `${U}\\Documents\\Respaldos`, "Respaldo documentos 2026-06.zip", 1.8, 160],
  ["C:", `${U}\\Videos\\Cursos`, "Curso de Python - clase 07.mp4", 1.6, 120],
  ["C:", `${U}\\Pictures\\Fotos 2025`, "Panorama costa.dng", 0.9, 330],
  ["C:", `${U}\\Documents\\Trabajo`, "Informe anual 2025.pdf", 0.31, 200],
  ["C:", `${U}\\Documents\\Trabajo`, "Presentacion clientes.pptx", 0.22, 14],
  ["C:", `${U}\\Desktop`, "Presupuesto 2026.xlsx", 0.002, 33],
  ["G:", "G:\\Mi unidad\\Videos", "Tutorial edición de video.mp4", 5.0, 58],
  ["G:", "G:\\Mi unidad\\Reuniones", "Reunión de equipo 2026-09.mp4", 4.4, 70],
  ["G:", "G:\\Mi unidad\\Fotos", "Album verano.zip", 1.2, 250],
  ["G:", "G:\\Mi unidad\\Documentos", "Contrato proveedor.pdf", 0.004, 90],
];
const rnd = (seed: number) => {
  let s = seed;
  return () => ((s = (s * 1664525 + 1013904223) >>> 0) / 2 ** 32);
};
const r1 = rnd(7);
const procedural: FileSpec[] = [];
for (let i = 30; i <= 53; i++) if (i !== 42) procedural.push(["C:", `${U}\\Videos\\Dron 2025`, `DJI_00${i}.MP4`, 0.7 + r1() * 2.7, 120 + Math.round(r1() * 90)]);
for (let i = 0; i < 18; i++) procedural.push(["C:", `${U}\\Pictures\\Fotos 2025`, `IMG_${String(4210 + i * 7).padStart(4, "0")}.jpg`, 0.004 + r1() * 0.01, 60 + Math.round(r1() * 200)]);
for (let i = 1; i <= 8; i++) if (i !== 3) procedural.push(["C:", `${U}\\Videos\\Cursos`, `Curso de fotografía - Módulo ${i}.mp4`, 0.6 + r1() * 0.9, 90 + i]);

let fileSeq = 100000;
export const FILES: EntryRow[] = [...hand, ...procedural].map(([vol, dir, name, gb, days]) => {
  const id = fileSeq++;
  const alloc = g(gb);
  const cloud = vol === "G:";
  return { key: keyOf(id, cloud ? 1 : 0), id, name, dir, isDir: false, size: alloc, alloc, mtime: ago(days), cat: EXT_CAT[extOf(name)] ?? 9, volume: vol, cloud, deleted: false };
});

// ------------------------------------------------------------------ query (the subset the screenshots use)

const UNIT: Record<string, number> = { "": 1, b: 1, kb: 1024, mb: 1024 ** 2, gb: GB, tb: GB * 1024 };
function parseSize(s: string): number | null {
  const m = /^([\d.,]+)\s*([a-z]*)$/i.exec(s.trim());
  if (!m || UNIT[m[2].toLowerCase()] === undefined) return null;
  return Math.round(parseFloat(m[1].replace(",", ".")) * UNIT[m[2].toLowerCase()]);
}
const CAT_QUERY = ["video", "imagenes", "documentos", "desarrollo", "modelos", "apps", "datos", "comprimidos", "sistema", "otros"];
const DATE_DAYS: Record<string, number> = { hoy: 1, semana: 7, mes: 30, ano: 365, año: 365 };

export function matcher(q: string): (r: EntryRow) => boolean {
  const terms: string[] = [];
  const excl: string[] = [];
  const exts: string[] = [];
  const cats: number[] = [];
  const under: string[] = [];
  let min = -1;
  let max = Infinity;
  let after = 0;
  for (const tok of q.toLowerCase().split(/\s+/).filter(Boolean)) {
    const [k, ...rest] = tok.split(":");
    const v = rest.join(":");
    if (tok.startsWith("-") && tok.length > 1) excl.push(tok.slice(1));
    else if (k === "tipo" && CAT_QUERY.includes(v)) cats.push(CAT_QUERY.indexOf(v));
    else if (k === "ext" && v) exts.push(v.replace(/^\./, ""));
    else if (k === "en" && v) under.push(v);
    else if (k === "fecha" && DATE_DAYS[v]) after = NOW - DATE_DAYS[v] * 86400;
    else if (k === "tamaño" || k === "tamano" || tok.startsWith(">") || tok.startsWith("<")) {
      const spec = k === "tamaño" || k === "tamano" ? v : tok;
      if (spec.includes("..")) {
        const [a, b] = spec.split("..");
        min = parseSize(a) ?? min;
        max = parseSize(b) ?? max;
      } else if (spec.startsWith(">")) min = parseSize(spec.slice(1)) ?? min;
      else if (spec.startsWith("<")) max = parseSize(spec.slice(1)) ?? max;
    } else terms.push(tok);
  }
  return (r) => {
    const name = r.name.toLowerCase();
    const full = `${r.dir}\\${r.name}`.toLowerCase();
    if (cats.length && (r.isDir || !cats.includes(r.cat))) return false;
    if (exts.length && !exts.includes(extOf(name))) return false;
    if (terms.some((t) => !(t.includes("\\") ? full : name).includes(t))) return false;
    if (excl.some((t) => name.includes(t))) return false;
    if (under.some((u) => !r.dir.toLowerCase().split("\\").includes(u))) return false;
    if (r.alloc < min || r.alloc > max) return false;
    if (after && r.mtime < after) return false;
    return true;
  };
}

export function sortRows(rows: EntryRow[], sort: string, q: string): EntryRow[] {
  const out = [...rows];
  const first = q.toLowerCase().split(/\s+/).find((t) => t && !t.includes(":") && !/^[<>-]/.test(t)) ?? "";
  const by: Record<string, (a: EntryRow, b: EntryRow) => number> = {
    name: (a, b) => a.name.localeCompare(b.name),
    size: (a, b) => b.alloc - a.alloc,
    date: (a, b) => b.mtime - a.mtime,
    path: (a, b) => a.dir.localeCompare(b.dir) || a.name.localeCompare(b.name),
    match: (a, b) => Number(b.name.toLowerCase().startsWith(first)) - Number(a.name.toLowerCase().startsWith(first)) || b.alloc - a.alloc,
  };
  return out.sort(by[sort] ?? by.match);
}

export const searchRows = (q: string, sort: string) => sortRows(FILES.filter(matcher(q)), sort, q);
export const largeRows = (letter: string, q: string) =>
  FILES.filter((r) => r.volume === letter && !r.cloud)
    .filter(matcher(q))
    .sort((a, b) => b.alloc - a.alloc);
/** With no filter, Grandes counts every file of the volume (the list only holds a sample of them). */
export const LARGE_ALL_TOTAL = TOTAL_FILES - 190_000;

// ------------------------------------------------------------------ Carpetas

export function folderPage(id: number | null, filter: string): FolderPage {
  let n = id !== null ? byId.get(id) : undefined;
  if (!n || !n.isDir || !n.kids.length) n = root;
  const crumbs: { id: number; name: string }[] = [];
  for (let c: Node | undefined = n; c; c = c.parent) crumbs.unshift({ id: c.id, name: c.name });
  const test = matcher(filter);
  const kids = n.kids.map(rowOf).filter(test).sort((a, b) => b.alloc - a.alloc);
  return { id: n.id, epoch: 1, crumbs, totals: { alloc: n.alloc, size: Math.round(n.alloc * 0.97), files: n.files, byCat: n.byCat }, total: kids.length, rows: kids };
}
/** The Mapa of a folder: the whole demo tree under it (it is small), children from the largest. */
export function mapPage(id: number | null): MapPage {
  let n = id !== null ? byId.get(id) : undefined;
  if (!n || !n.isDir || !n.kids.length) n = root;
  const crumbs: { id: number; name: string }[] = [];
  for (let c: Node | undefined = n; c; c = c.parent) crumbs.unshift({ id: c.id, name: c.name });
  const nodes: MapNode[] = [];
  const add = (x: Node, parent: number) => {
    nodes.push({ id: x.id, parent, name: x.name, alloc: x.alloc, cat: dominant(x), isDir: x.isDir, rest: 0 });
    const at = nodes.length - 1;
    for (const k of [...x.kids].sort((a, b) => b.alloc - a.alloc)) add(k, at);
  };
  add(n, -1);
  return { id: n.id, epoch: 1, crumbs, totals: { alloc: n.alloc, size: Math.round(n.alloc * 0.97), files: n.files, byCat: n.byCat }, path: pathOf(n), nodes };
}

/** The id of a folder by its path under C: (for `?folder=` in the demo). */
export function folderIdByPath(path: string): number | undefined {
  let n: Node = root;
  for (const part of path.split("\\").filter(Boolean).slice(1)) {
    const k = n.kids.find((x) => x.name.toLowerCase() === part.toLowerCase());
    if (!k) return undefined;
    n = k;
  }
  return n.id;
}

// ------------------------------------------------------------------ Tipos

const SHARES: [string, number][][] = [
  [["mp4", 0.46], ["mkv", 0.22], ["mov", 0.14], ["mp3", 0.07], ["flac", 0.04], ["avi", 0.03], ["(otras)", 0.04]],
  [["jpg", 0.38], ["png", 0.22], ["heic", 0.14], ["dng", 0.12], ["webp", 0.07], ["gif", 0.04], ["(otras)", 0.03]],
  [["pdf", 0.42], ["xlsx", 0.2], ["docx", 0.18], ["pptx", 0.1], ["txt", 0.06], ["(otras)", 0.04]],
  [["js", 0.27], ["rlib", 0.21], ["ts", 0.14], ["py", 0.11], ["json", 0.09], ["map", 0.07], ["pyc", 0.05], ["(sin extensión)", 0.03], ["(otras)", 0.03]],
  [["gguf", 0.62], ["safetensors", 0.27], ["bin", 0.07], ["onnx", 0.03], ["(otras)", 0.01]],
  [["dll", 0.46], ["exe", 0.24], ["msi", 0.11], ["pak", 0.09], ["(otras)", 0.06], ["(sin extensión)", 0.04]],
  [["vhdx", 0.7], ["db", 0.09], ["ldb", 0.06], ["log", 0.05], ["sqlite", 0.04], ["bin", 0.03], ["(sin extensión)", 0.02], ["(otras)", 0.01]],
  [["iso", 0.52], ["zip", 0.27], ["7z", 0.1], ["rar", 0.05], ["gz", 0.04], ["(otras)", 0.02]],
  [["sys", 0.36], ["dll", 0.28], ["mui", 0.09], ["(otras)", 0.09], ["etl", 0.07], ["cab", 0.06], ["(sin extensión)", 0.05]],
  [["tmp", 0.3], ["dat", 0.2], ["log", 0.15], ["bak", 0.1], ["(sin extensión)", 0.09], ["cache", 0.08], ["(otras)", 0.08]],
];
export function typesOf(): CatTotal[] {
  return SHARES.map((list, cat) => {
    const bytes = ROOT_BYCAT[cat];
    const exts = list.map(([ext, s]) => ({ ext, bytes: Math.round(bytes * s), files: Math.max(1, Math.round(typeFiles[cat] * (ext.startsWith("(") ? s * 1.5 : s))) }));
    exts.sort((a, b) => b.bytes - a.bytes);
    return { cat, bytes, files: typeFiles[cat], exts };
  }).sort((a, b) => b.bytes - a.bytes);
}

// ------------------------------------------------------------------ Proyectos

export function projectsOf(filter: string): ProjectRow[] {
  const test = filter.trim() ? matcher(filter) : () => true;
  const out: ProjectRow[] = [];
  for (const n of proyectos.kids) {
    if (!n.proj || !test(rowOf(n))) continue;
    const heavy: HeavyRow[] = n.kids
      .filter((k) => k.heavy)
      .map((k) => ({ row: rowOf(k), kind: k.heavy!.kind, hint: k.heavy!.hint }))
      .sort((a, b) => b.row.alloc - a.row.alloc);
    out.push({ row: rowOf(n), markers: n.proj.markers, heavyAlloc: heavy.reduce((a, h) => a + h.row.alloc, 0), lastActivity: ago(n.proj.last), heavy });
  }
  return out.sort((a, b) => b.row.alloc - a.row.alloc);
}

// ------------------------------------------------------------------ Limpieza

let cleanSeq = 500000;
const item = (dir: string, name: string, gb: number, days: number, isDir = true): EntryRow => {
  const id = cleanSeq++;
  return { key: keyOf(id), id, name, dir, isDir, size: g(gb), alloc: g(gb), mtime: ago(days), cat: isDir ? 6 : 9, volume: "C:", cloud: false, deleted: false };
};
const L = `${U}\\AppData\\Local`;
const grp = (key: string, title: string, items: EntryRow[], note: string | null = null, noteArg: string | null = null): CleanupGroup => ({
  key,
  title,
  note,
  noteArg,
  alloc: items.reduce((a, r) => a + r.alloc, 0),
  action: "recycle",
  items: [...items].sort((a, b) => b.alloc - a.alloc),
});
export function cleanupOf(filter: string): CleanupGroup[] {
  const staleDeps = projectsOf("")
    .filter((p) => p.lastActivity < ago(60))
    .flatMap((p) => p.heavy.filter((h) => h.kind === "nodeModules" || h.kind === "venv").map((h) => ({ ...h.row })));
  const groups: CleanupGroup[] = [
    grp("temp-user", "Temporales del usuario", [
      item(`${L}\\Temp`, "setup-cache-7f3a9c.tmp", 2.2, 3, false),
      item(`${L}\\Temp`, "npm-9843-a1b2c3d4", 0.46, 9),
      item(`${L}\\Temp`, "pip-unpack-4kd8s1x2", 0.31, 21),
      item(`${L}\\Temp`, "chrome_installer_tmp", 0.22, 33),
      item(`${L}\\Temp`, "msedge_url_fetcher", 0.12, 48),
      item(`${L}\\Temp`, "installer.log", 0.04, 12, false),
    ]),
    grp("temp-windows", "Temporales de Windows", [item("C:\\Windows\\Temp", "CBS", 0.62, 40), item("C:\\Windows\\Temp", "MpCmdRun-20260918.log", 0.21, 70, false), item("C:\\Windows\\Temp", "DismHost", 0.08, 25)]),
    grp(
      "browser-cache",
      "Cachés de navegadores",
      [
        item(`${L}\\Google\\Chrome\\User Data\\Default\\Cache`, "Cache_Data", 1.9, 1),
        item(`${L}\\Google\\Chrome\\User Data\\Default\\Code Cache`, "js", 0.8, 1),
        item(`${L}\\Microsoft\\Edge\\User Data\\Default\\Cache`, "Cache_Data", 0.61, 2),
        item(`${L}\\Google\\Chrome\\User Data\\Profile 1\\Cache`, "Cache_Data", 0.34, 6),
        item(`${L}\\Google\\Chrome\\User Data\\Default`, "GPUCache", 0.05, 1),
      ],
      "Cerrá Chrome y Edge antes: hay archivos en uso",
      "Chrome y Edge",
    ),
    grp("tool-cache", "Cachés de herramientas", [
      item(L, "npm-cache", 2.1, 12),
      item(`${U}\\.cargo\\registry`, "cache", 1.6, 30),
      item(`${L}\\pip`, "Cache", 1.2, 30),
      item(`${L}\\Yarn`, "Cache", 0.9, 80),
      item(`${L}\\NuGet`, "v3-cache", 0.7, 55),
    ]),
    grp("crash-dumps", "Volcados de errores", [
      item(`${L}\\CrashDumps`, "chrome.exe.4128.dmp", 0.9, 45, false),
      item("C:\\ProgramData\\Microsoft\\Windows\\WER\\ReportArchive", "Critical_x64_8e41", 0.55, 120),
      item(`${L}\\CrashDumps`, "node.exe.9021.dmp", 0.3, 60, false),
    ]),
    grp("old-downloads", "Descargas viejas", [
      item(`${U}\\Downloads`, "Win11_23H2_Spanish_x64.iso", 6.2, 430, false),
      item(`${U}\\Downloads`, "cuda_12.1_windows.exe", 3.0, 520, false),
      item(`${U}\\Downloads`, "blender-4.2.0-windows-x64.zip", 0.43, 400, false),
      item(`${U}\\Downloads`, "Instalador viejo", 1.3, 380),
    ]),
    grp("stale-deps", "Dependencias sin uso", staleDeps),
  ].filter((x) => x.items.length);
  const test = filter.trim() ? matcher(filter) : null;
  const shown = test ? groups.map((x) => grp(x.key, x.title, x.items.filter(test), x.note, x.noteArg)).filter((x) => x.items.length) : groups;
  shown.sort((a, b) => b.alloc - a.alloc);
  if (!test) shown.push({ key: "recycle-bin", title: "Papelera", note: "Se vacía desde Windows", noteArg: null, alloc: g(3.1), action: "openRecycleBin", items: [] });
  return shown;
}

// ------------------------------------------------------------------ Apps

const app = (name: string, publisher: string | null, location: string | null, gb: number, fromIndex: boolean, installDate: string): AppRow => ({ name, publisher, location, bytes: g(gb), fromIndex, installDate });
export const APPS: AppRow[] = [
  app("Visual Studio Build Tools 2022", "Microsoft Corporation", "C:\\Program Files (x86)\\Microsoft Visual Studio\\2022\\BuildTools", 6.8, false, "2025-03-18"),
  app("Docker Desktop", "Docker Inc.", "C:\\Program Files\\Docker\\Docker", 3.4, true, "2026-09-02"),
  app("Blender", "Blender Foundation", "C:\\Program Files\\Blender Foundation\\Blender 4.5", 1.9, true, "2026-07-11"),
  app("LibreOffice 25.8", "The Document Foundation", "C:\\Program Files\\LibreOffice", 1.2, true, "2026-08-21"),
  app("Google Chrome", "Google LLC", "C:\\Program Files\\Google\\Chrome\\Application", 0.67, true, "2026-11-20"),
  app("OBS Studio", "OBS Project", "C:\\Program Files\\obs-studio", 0.52, true, "2026-10-09"),
  app("Spotify", "Spotify AB", `${U}\\AppData\\Roaming\\Spotify`, 0.39, false, "2026-11-22"),
  app("Visual Studio Code", "Microsoft Corporation", `${U}\\AppData\\Local\\Programs\\Microsoft VS Code`, 0.38, true, "2026-11-18"),
  app("Git", "The Git Development Community", "C:\\Program Files\\Git", 0.35, true, "2026-06-30"),
  app("Python 3.13.1 (64-bit)", "Python Software Foundation", `${U}\\AppData\\Local\\Programs\\Python\\Python313`, 0.31, true, "2026-02-14"),
  app("VLC media player", "VideoLAN", "C:\\Program Files\\VideoLAN\\VLC", 0.21, true, "2025-12-05"),
  app("Node.js", "Node.js Foundation", "C:\\Program Files\\nodejs", 0.09, true, "2026-10-27"),
  app("7-Zip 24.09 (x64)", "Igor Pavlov", "C:\\Program Files\\7-Zip", 0.0028, true, "2025-05-12"),
];
