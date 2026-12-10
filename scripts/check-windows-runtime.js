#!/usr/bin/env node
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);

export const WINDOWS_DYNAMIC_RUNTIMES = [
  /^VCRUNTIME.*\.DLL$/i,
  /^MSVCP.*\.DLL$/i,
  /^MSVCR.*\.DLL$/i,
  /^UCRTBASED?\.DLL$/i,
  /^API-MS-WIN-CRT-.*\.DLL$/i,
];

function assertRange(image, offset, length, label) {
  if (offset < 0 || length < 0 || offset + length > image.length) {
    throw new Error(`invalid PE: ${label} is outside the file`);
  }
}

function readCString(image, offset) {
  assertRange(image, offset, 1, 'import name');
  const end = image.indexOf(0, offset);
  if (end === -1) {
    throw new Error('invalid PE: unterminated import name');
  }
  return image.toString('ascii', offset, end);
}

export function listPeImports(binary) {
  const image = Buffer.isBuffer(binary) ? binary : fs.readFileSync(binary);
  assertRange(image, 0, 0x40, 'DOS header');
  if (image.toString('ascii', 0, 2) !== 'MZ') {
    throw new Error('invalid PE: missing MZ header');
  }

  const peOffset = image.readUInt32LE(0x3c);
  assertRange(image, peOffset, 24, 'PE header');
  if (image.toString('binary', peOffset, peOffset + 4) !== 'PE\0\0') {
    throw new Error('invalid PE: missing PE signature');
  }

  const sectionCount = image.readUInt16LE(peOffset + 6);
  const optionalSize = image.readUInt16LE(peOffset + 20);
  const optionalOffset = peOffset + 24;
  assertRange(image, optionalOffset, optionalSize, 'optional header');
  const magic = image.readUInt16LE(optionalOffset);
  const dataDirectoryOffset =
    magic === 0x20b ? optionalOffset + 112 : magic === 0x10b ? optionalOffset + 96 : -1;
  if (dataDirectoryOffset < 0) {
    throw new Error(`invalid PE: unsupported optional-header magic 0x${magic.toString(16)}`);
  }
  if (dataDirectoryOffset + 16 > optionalOffset + optionalSize) {
    throw new Error('invalid PE: import data directory is outside the optional header');
  }
  const importRva = image.readUInt32LE(dataDirectoryOffset + 8);
  if (importRva === 0) {
    return [];
  }

  const sectionOffset = optionalOffset + optionalSize;
  assertRange(image, sectionOffset, sectionCount * 40, 'section table');
  const sections = [];
  for (let index = 0; index < sectionCount; index += 1) {
    const offset = sectionOffset + index * 40;
    sections.push({
      virtualSize: image.readUInt32LE(offset + 8),
      virtualAddress: image.readUInt32LE(offset + 12),
      rawSize: image.readUInt32LE(offset + 16),
      rawOffset: image.readUInt32LE(offset + 20),
    });
  }

  function rvaToOffset(rva) {
    for (const section of sections) {
      const size = Math.max(section.virtualSize, section.rawSize);
      if (rva >= section.virtualAddress && rva < section.virtualAddress + size) {
        const offset = section.rawOffset + (rva - section.virtualAddress);
        assertRange(image, offset, 1, `RVA 0x${rva.toString(16)}`);
        return offset;
      }
    }
    throw new Error(`invalid PE: unmapped RVA 0x${rva.toString(16)}`);
  }

  const imports = [];
  let descriptorOffset = rvaToOffset(importRva);
  for (let count = 0; count < 4096; count += 1) {
    assertRange(image, descriptorOffset, 20, 'import descriptor');
    const descriptor = image.subarray(descriptorOffset, descriptorOffset + 20);
    if (descriptor.every((byte) => byte === 0)) {
      return imports;
    }
    const nameRva = image.readUInt32LE(descriptorOffset + 12);
    imports.push(readCString(image, rvaToOffset(nameRva)));
    descriptorOffset += 20;
  }
  throw new Error('invalid PE: unterminated import table');
}

export function findDynamicWindowsRuntime(binary) {
  return listPeImports(binary).find((name) =>
    WINDOWS_DYNAMIC_RUNTIMES.some((pattern) => pattern.test(name)),
  );
}

export function assertStaticWindowsRuntime(binary) {
  const runtime = findDynamicWindowsRuntime(binary);
  if (runtime) {
    throw new Error(
      `Windows binary imports ${runtime}; build it with the static CRT`,
    );
  }
}

function isMain() {
  if (!process.argv[1]) return false;
  const argvPath = path.resolve(process.argv[1]);
  try {
    return fs.realpathSync(argvPath) === fs.realpathSync(__filename);
  } catch {
    return argvPath === __filename;
  }
}

if (isMain()) {
  const binary = process.argv[2];
  if (!binary) {
    console.error('usage: node scripts/check-windows-runtime.js <blink.exe>');
    process.exitCode = 2;
  } else {
    try {
      assertStaticWindowsRuntime(binary);
      console.log('Windows binary is self-contained (static CRT).');
    } catch (error) {
      console.error(error.message);
      process.exitCode = 1;
    }
  }
}
