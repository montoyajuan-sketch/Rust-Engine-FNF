#!/usr/bin/env node
"use strict";

/**
 * Bake Psych-style RGBPalette atlases into PNG files.
 *
 * The RGB transform matches Psych Engine's RGBPalette shader:
 *   output.rgb = min(source.r * palette.r
 *                  + source.g * palette.g
 *                  + source.b * palette.b, 1.0)
 *   output.a = source.a
 *
 * No npm dependencies are required. PNG decoding/encoding uses Node's
 * built-in zlib and supports 8-bit, non-interlaced grayscale, RGB, indexed,
 * grayscale-alpha, and RGBA PNGs.
 */

const fs = require("node:fs");
const path = require("node:path");
const zlib = require("node:zlib");

const LANES = ["left", "down", "up", "right"];
const HOLD_COLORS = ["purple", "blue", "green", "red"];

const NORMAL_PALETTES = {
  left: [
    [194, 75, 153],
    [255, 255, 255],
    [60, 31, 86],
  ],
  down: [
    [0, 255, 255],
    [255, 255, 255],
    [21, 66, 183],
  ],
  up: [
    [18, 250, 5],
    [255, 255, 255],
    [10, 68, 71],
  ],
  right: [
    [249, 57, 63],
    [255, 255, 255],
    [101, 16, 56],
  ],
};

const PIXEL_PALETTES = {
  left: [
    [226, 118, 255],
    [255, 249, 255],
    [96, 0, 141],
  ],
  down: [
    [61, 202, 255],
    [244, 255, 255],
    [0, 48, 96],
  ],
  up: [
    [113, 227, 0],
    [246, 255, 230],
    [0, 49, 0],
  ],
  right: [
    [255, 136, 78],
    [255, 250, 245],
    [108, 0, 0],
  ],
};

const HURT_PALETTE = [
  [16, 16, 16],
  [255, 0, 0],
  [153, 0, 34],
];

const SPLASH_PALETTES = {
  purple: NORMAL_PALETTES.left,
  blue: NORMAL_PALETTES.down,
  green: NORMAL_PALETTES.up,
  red: NORMAL_PALETTES.right,
};

const PNG_SIGNATURE = Buffer.from([
  0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a,
]);

let crcTable;

function getCrcTable() {
  if (crcTable) return crcTable;

  crcTable = new Uint32Array(256);
  for (let n = 0; n < 256; n += 1) {
    let c = n;
    for (let k = 0; k < 8; k += 1) {
      c = (c & 1) ? (0xedb88320 ^ (c >>> 1)) : (c >>> 1);
    }
    crcTable[n] = c >>> 0;
  }
  return crcTable;
}

function crc32(buffer) {
  const table = getCrcTable();
  let c = 0xffffffff;

  for (let i = 0; i < buffer.length; i += 1) {
    c = table[(c ^ buffer[i]) & 0xff] ^ (c >>> 8);
  }

  return (c ^ 0xffffffff) >>> 0;
}

function paethPredictor(a, b, c) {
  const p = a + b - c;
  const pa = Math.abs(p - a);
  const pb = Math.abs(p - b);
  const pc = Math.abs(p - c);

  if (pa <= pb && pa <= pc) return a;
  if (pb <= pc) return b;
  return c;
}

function readPng(filePath) {
  if (!fs.existsSync(filePath)) {
    throw new Error("No se encontró el PNG: " + filePath);
  }

  const file = fs.readFileSync(filePath);
  if (
    file.length < 8 ||
    !file.subarray(0, 8).equals(PNG_SIGNATURE)
  ) {
    throw new Error("El archivo no tiene una firma PNG válida: " + filePath);
  }

  let width = 0;
  let height = 0;
  let bitDepth = 0;
  let colorType = -1;
  let compressionMethod = 0;
  let filterMethod = 0;
  let interlaceMethod = 0;
  let palette = null;
  let transparency = null;
  const idatChunks = [];

  let offset = 8;
  while (offset + 12 <= file.length) {
    const length = file.readUInt32BE(offset);
    const type = file.toString("ascii", offset + 4, offset + 8);
    const dataStart = offset + 8;
    const dataEnd = dataStart + length;

    if (dataEnd + 4 > file.length) {
      throw new Error("Chunk PNG truncado (" + type + "): " + filePath);
    }

    const data = file.subarray(dataStart, dataEnd);

    if (type === "IHDR") {
      if (length !== 13) throw new Error("IHDR inválido: " + filePath);
      width = data.readUInt32BE(0);
      height = data.readUInt32BE(4);
      bitDepth = data[8];
      colorType = data[9];
      compressionMethod = data[10];
      filterMethod = data[11];
      interlaceMethod = data[12];
    } else if (type === "PLTE") {
      palette = Buffer.from(data);
    } else if (type === "tRNS") {
      transparency = Buffer.from(data);
    } else if (type === "IDAT") {
      idatChunks.push(data);
    } else if (type === "IEND") {
      break;
    }

    offset = dataEnd + 4;
  }

  if (!width || !height) {
    throw new Error("El PNG no contiene dimensiones válidas: " + filePath);
  }
  if (bitDepth !== 8 || interlaceMethod !== 0) {
    throw new Error(
      "PNG no compatible (se requiere 8-bit sin entrelazado): " + filePath
    );
  }
  if (compressionMethod !== 0 || filterMethod !== 0) {
    throw new Error("Método PNG no compatible: " + filePath);
  }

  const channelsByType = {
    0: 1, // grayscale
    2: 3, // RGB
    3: 1, // indexed color
    4: 2, // grayscale + alpha
    6: 4, // RGBA
  };
  const channels = channelsByType[colorType];

  if (!channels) {
    throw new Error("Tipo de color PNG no compatible: " + colorType);
  }
  if (colorType === 3 && (!palette || palette.length % 3 !== 0)) {
    throw new Error("PNG indexado sin paleta PLTE válida: " + filePath);
  }

  const rowBytes = width * channels;
  const bytesPerPixel = channels;
  const inflated = zlib.inflateSync(Buffer.concat(idatChunks));
  const expectedLength = height * (rowBytes + 1);

  if (inflated.length !== expectedLength) {
    throw new Error(
      "Tamaño de datos PNG inesperado en " +
      filePath +
      " (esperado " +
      expectedLength +
      ", recibido " +
      inflated.length +
      ")"
    );
  }

  const decoded = Buffer.alloc(height * rowBytes);
  let inputOffset = 0;

  for (let y = 0; y < height; y += 1) {
    const filter = inflated[inputOffset];
    inputOffset += 1;

    if (filter < 0 || filter > 4) {
      throw new Error("Filtro PNG desconocido (" + filter + "): " + filePath);
    }

    const rowOffset = y * rowBytes;
    const previousOffset = rowOffset - rowBytes;

    for (let x = 0; x < rowBytes; x += 1) {
      const raw = inflated[inputOffset + x];
      const left = x >= bytesPerPixel
        ? decoded[rowOffset + x - bytesPerPixel]
        : 0;
      const up = y > 0 ? decoded[previousOffset + x] : 0;
      const upLeft = (y > 0 && x >= bytesPerPixel)
        ? decoded[previousOffset + x - bytesPerPixel]
        : 0;

      let predictor = 0;
      if (filter === 1) predictor = left;
      else if (filter === 2) predictor = up;
      else if (filter === 3) predictor = Math.floor((left + up) / 2);
      else if (filter === 4) predictor = paethPredictor(left, up, upLeft);

      decoded[rowOffset + x] = (raw + predictor) & 0xff;
    }

    inputOffset += rowBytes;
  }

  const rgba = Buffer.alloc(width * height * 4);

  for (let y = 0; y < height; y += 1) {
    const sourceRow = y * rowBytes;
    const targetRow = y * width * 4;

    for (let x = 0; x < width; x += 1) {
      const sourceIndex = sourceRow + x * channels;
      const targetIndex = targetRow + x * 4;

      if (colorType === 6) {
        rgba[targetIndex] = decoded[sourceIndex];
        rgba[targetIndex + 1] = decoded[sourceIndex + 1];
        rgba[targetIndex + 2] = decoded[sourceIndex + 2];
        rgba[targetIndex + 3] = decoded[sourceIndex + 3];
      } else if (colorType === 2) {
        const r = decoded[sourceIndex];
        const g = decoded[sourceIndex + 1];
        const b = decoded[sourceIndex + 2];
        let a = 255;

        if (transparency && transparency.length >= 6) {
          const tr = transparency.readUInt16BE(0);
          const tg = transparency.readUInt16BE(2);
          const tb = transparency.readUInt16BE(4);
          if (r === tr && g === tg && b === tb) a = 0;
        }

        rgba[targetIndex] = r;
        rgba[targetIndex + 1] = g;
        rgba[targetIndex + 2] = b;
        rgba[targetIndex + 3] = a;
      } else if (colorType === 3) {
        const paletteIndex = decoded[sourceIndex];
        const paletteOffset = paletteIndex * 3;

        if (paletteOffset + 2 >= palette.length) {
          throw new Error("Índice PLTE fuera de rango: " + filePath);
        }

        rgba[targetIndex] = palette[paletteOffset];
        rgba[targetIndex + 1] = palette[paletteOffset + 1];
        rgba[targetIndex + 2] = palette[paletteOffset + 2];
        rgba[targetIndex + 3] = (
          transparency && paletteIndex < transparency.length
        ) ? transparency[paletteIndex] : 255;
      } else if (colorType === 0) {
        const gray = decoded[sourceIndex];
        const transparentGray = (
          transparency && transparency.length >= 2
        ) ? transparency.readUInt16BE(0) : -1;

        rgba[targetIndex] = gray;
        rgba[targetIndex + 1] = gray;
        rgba[targetIndex + 2] = gray;
        rgba[targetIndex + 3] = gray === transparentGray ? 0 : 255;
      } else if (colorType === 4) {
        const gray = decoded[sourceIndex];
        rgba[targetIndex] = gray;
        rgba[targetIndex + 1] = gray;
        rgba[targetIndex + 2] = gray;
        rgba[targetIndex + 3] = decoded[sourceIndex + 1];
      }
    }
  }

  return { width, height, rgba };
}

function pngChunk(type, data) {
  const typeBuffer = Buffer.from(type, "ascii");
  const result = Buffer.alloc(data.length + 12);

  result.writeUInt32BE(data.length, 0);
  typeBuffer.copy(result, 4);
  data.copy(result, 8);
  result.writeUInt32BE(
    crc32(Buffer.concat([typeBuffer, data])),
    data.length + 8
  );

  return result;
}

function encodePng(image) {
  const rowBytes = image.width * 4;
  const raw = Buffer.alloc(image.height * (rowBytes + 1));

  for (let y = 0; y < image.height; y += 1) {
    const targetOffset = y * (rowBytes + 1);
    raw[targetOffset] = 0; // PNG filter: None
    image.rgba.copy(
      raw,
      targetOffset + 1,
      y * rowBytes,
      (y + 1) * rowBytes
    );
  }

  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(image.width, 0);
  ihdr.writeUInt32BE(image.height, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 6; // RGBA
  ihdr[10] = 0;
  ihdr[11] = 0;
  ihdr[12] = 0;

  return Buffer.concat([
    PNG_SIGNATURE,
    pngChunk("IHDR", ihdr),
    pngChunk("IDAT", zlib.deflateSync(raw, { level: 9 })),
    pngChunk("IEND", Buffer.alloc(0)),
  ]);
}

function roundToEven(value) {
  const floor = Math.floor(value);
  const fraction = value - floor;

  if (Math.abs(fraction - 0.5) < 1e-10) {
    return (floor % 2 === 0) ? floor : floor + 1;
  }
  return Math.round(value);
}

function recolorImage(source, palette, pixelAmount) {
  const amount = pixelAmount || 1;
  if (!Number.isInteger(amount) || amount < 1) {
    throw new Error("pixelAmount debe ser un entero >= 1.");
  }

  const output = {
    width: source.width,
    height: source.height,
    rgba: Buffer.alloc(source.rgba.length),
  };

  const colors = palette.map((color) => color.map((component) => component / 255));

  for (let y = 0; y < source.height; y += 1) {
    const sampleY = Math.floor(y / amount) * amount;

    for (let x = 0; x < source.width; x += 1) {
      const sampleX = Math.floor(x / amount) * amount;
      const sourceIndex = (sampleY * source.width + sampleX) * 4;
      const targetIndex = (y * source.width + x) * 4;

      const r = source.rgba[sourceIndex] / 255;
      const g = source.rgba[sourceIndex + 1] / 255;
      const b = source.rgba[sourceIndex + 2] / 255;

      for (let channel = 0; channel < 3; channel += 1) {
        const mapped = Math.min(
          1,
          r * colors[0][channel] +
          g * colors[1][channel] +
          b * colors[2][channel]
        );
        output.rgba[targetIndex + channel] = roundToEven(mapped * 255);
      }

      // RGBPalette keeps the template's alpha. Pixel mode samples alpha
      // from the same top-left pixel used for the pixelated RGB value.
      output.rgba[targetIndex + 3] = source.rgba[sourceIndex + 3];
    }
  }

  return output;
}

function matrixFromPalette(palette) {
  // RGBPalette stores three RGB vectors. This converts them to a matrix
  // whose columns correspond to the template's red, green, and blue masks.
  return [
    [palette[0][0] / 255, palette[1][0] / 255, palette[2][0] / 255],
    [palette[0][1] / 255, palette[1][1] / 255, palette[2][1] / 255],
    [palette[0][2] / 255, palette[1][2] / 255, palette[2][2] / 255],
  ];
}

function invert3x3(m) {
  const a = m[0][0], b = m[0][1], c = m[0][2];
  const d = m[1][0], e = m[1][1], f = m[1][2];
  const g = m[2][0], h = m[2][1], i = m[2][2];

  const A = e * i - f * h;
  const B = c * h - b * i;
  const C = b * f - c * e;
  const D = f * g - d * i;
  const E = a * i - c * g;
  const F = c * d - a * f;
  const G = d * h - e * g;
  const H = b * g - a * h;
  const I = a * e - b * d;
  const determinant = a * A + b * D + c * G;

  if (Math.abs(determinant) < 1e-10) {
    throw new Error("La paleta RGB del hold cover no es invertible.");
  }

  const scale = 1 / determinant;
  return [
    [A * scale, B * scale, C * scale],
    [D * scale, E * scale, F * scale],
    [G * scale, H * scale, I * scale],
  ];
}

function multiplyMatrixVector(matrix, vector) {
  return [
    matrix[0][0] * vector[0] + matrix[0][1] * vector[1] + matrix[0][2] * vector[2],
    matrix[1][0] * vector[0] + matrix[1][1] * vector[1] + matrix[1][2] * vector[2],
    matrix[2][0] * vector[0] + matrix[2][1] * vector[1] + matrix[2][2] * vector[2],
  ];
}

function writeImage(filePath, image, dryRun) {
  if (dryRun) return;

  fs.mkdirSync(path.dirname(filePath), { recursive: true });
  fs.writeFileSync(filePath, encodePng(image));

  const check = readPng(filePath);
  if (check.width !== image.width || check.height !== image.height) {
    throw new Error("Cambió el tamaño del PNG generado: " + filePath);
  }

  for (let i = 3; i < image.rgba.length; i += 4) {
    if (check.rgba[i] !== image.rgba[i]) {
      throw new Error("Cambió el canal alfa del PNG generado: " + filePath);
    }
  }
}

function processAtlas(root, relativeSource, relativeOutput, palette, options) {
  const sourcePath = path.join(root, relativeSource);
  const outputPath = path.join(root, relativeOutput);
  const source = readPng(sourcePath);
  const output = recolorImage(source, palette, options.pixelAmount || 1);

  writeImage(outputPath, output, options.dryRun);

  const bytes = options.dryRun
    ? " (dry-run)"
    : " (" + fs.statSync(outputPath).size.toLocaleString("en-US") + " bytes)";

  console.log(
    "  " + relativeOutput +
    " [" + output.width + "x" + output.height + "]" + bytes
  );
}

function processHoldCovers(root, options) {
  const folder = path.join(root, "assets", "images", "noteHoldCovers");
  const templatePath = path.join(folder, "holdCoverPurple.png");
  const template = readPng(templatePath);

  // The purple atlas is the RGB reference. Reversing its known Psych palette
  // recovers the three color masks; the other lane palettes are then baked
  // using the exact same channel-mapping equation.
  const sourceMatrix = matrixFromPalette(NORMAL_PALETTES.left);
  const inverse = invert3x3(sourceMatrix);

  const existing = {};
  for (const color of HOLD_COLORS) {
    const filePath = path.join(folder, "holdCover" + titleCase(color) + ".png");
    if (fs.existsSync(filePath)) {
      existing[color] = readPng(filePath);
      if (
        existing[color].width !== template.width ||
        existing[color].height !== template.height
      ) {
        throw new Error(
          "El atlas holdCover" + titleCase(color) +
          " no coincide en tamaño con la plantilla Purple."
        );
      }
    }
  }

  console.log("Hold covers (plantilla RGB: holdCoverPurple.png):");

  for (const color of HOLD_COLORS) {
    if (color === "purple") {
      console.log("  holdCoverPurple.png [plantilla original, sin modificar]");
      continue;
    }

    const targetPath = path.join(
      folder,
      "holdCover" + titleCase(color) + ".png"
    );
    const target = {
      width: template.width,
      height: template.height,
      rgba: Buffer.alloc(template.rgba.length),
    };
    const targetPalette = matrixFromPalette(SPLASH_PALETTES[color]);
    const targetAlpha = existing[color]
      ? existing[color].rgba
      : template.rgba;

    for (let pixel = 0; pixel < template.width * template.height; pixel += 1) {
      const index = pixel * 4;
      const sourceRgb = [
        template.rgba[index] / 255,
        template.rgba[index + 1] / 255,
        template.rgba[index + 2] / 255,
      ];
      const mask = multiplyMatrixVector(inverse, sourceRgb);
      const mapped = multiplyMatrixVector(targetPalette, mask);

      target.rgba[index] = roundToEven(
        Math.max(0, Math.min(1, mapped[0])) * 255
      );
      target.rgba[index + 1] = roundToEven(
        Math.max(0, Math.min(1, mapped[1])) * 255
      );
      target.rgba[index + 2] = roundToEven(
        Math.max(0, Math.min(1, mapped[2])) * 255
      );

      // Keep each lane atlas' original alpha/edge coverage when available.
      target.rgba[index + 3] = targetAlpha[index + 3];
    }

    writeImage(targetPath, target, options.dryRun);

    const bytes = options.dryRun
      ? " (dry-run)"
      : " (" + fs.statSync(targetPath).size.toLocaleString("en-US") + " bytes)";

    console.log(
      "  " + path.relative(root, targetPath).replace(/\\/g, "/") +
      " [" + target.width + "x" + target.height + "]" + bytes
    );
  }

  console.log(
    "  pixelNoteHoldCover.png: sin cambios (atlas blanco compartido, no usa RGB por carril)."
  );
}

function titleCase(value) {
  return value.charAt(0).toUpperCase() + value.slice(1);
}

function parseArguments(argv) {
  let root = path.resolve(__dirname, "..");
  let dryRun = false;

  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];

    if (arg === "--root") {
      if (!argv[index + 1]) {
        throw new Error("Falta la ruta después de --root.");
      }
      root = path.resolve(argv[index + 1]);
      index += 1;
    } else if (arg.startsWith("--root=")) {
      root = path.resolve(arg.slice("--root=".length));
    } else if (arg === "--dry-run") {
      dryRun = true;
    } else if (arg === "--help" || arg === "-h") {
      console.log("Uso: node tools/process_note_textures.js [--root RUTA] [--dry-run]");
      process.exit(0);
    } else {
      throw new Error("Argumento desconocido: " + arg);
    }
  }

  return { root, dryRun };
}

function main() {
  const options = parseArguments(process.argv.slice(2));
  const root = options.root;

  console.log("Rust Engine - hold cover generator");
  console.log("Project: " + root);
  console.log("Mode: " + (options.dryRun ? "dry-run (no escribe archivos)" : "write"));
  console.log("");
  console.log("Hold covers (the only generated RGB assets):");
  processHoldCovers(root, options);
  console.log("");
  console.log(
    options.dryRun
      ? "OK: auditor├¡a terminada; no se modific├│ ning├║n archivo."
      : "OK: variantes de hold covers generadas. Notes y splashes se recolorean en memoria."
  );
}

try {
  main();
} catch (error) {
  console.error("ERROR: " + (error && error.message ? error.message : String(error)));
  process.exitCode = 1;
}
