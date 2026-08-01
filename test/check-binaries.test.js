const { test } = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const { validateBinaries } = require('../scripts/check-binaries');
const { PLATFORMS } = require('../scripts/resolve-binary');
const {
  findDynamicWindowsRuntime,
  listPeImports,
} = require('../scripts/check-windows-runtime');

function peFixture(imports = [], extraText = '') {
  const image = Buffer.alloc(0x1000);
  const peOffset = 0x80;
  const optionalOffset = peOffset + 24;
  const optionalSize = 0xf0;
  const sectionOffset = optionalOffset + optionalSize;
  const sectionRva = 0x1000;
  const sectionRawOffset = 0x200;

  image.write('MZ', 0, 'ascii');
  image.writeUInt32LE(peOffset, 0x3c);
  image.write('PE\0\0', peOffset, 'binary');
  image.writeUInt16LE(0x8664, peOffset + 4);
  image.writeUInt16LE(1, peOffset + 6);
  image.writeUInt16LE(optionalSize, peOffset + 20);
  image.writeUInt16LE(0x22, peOffset + 22);
  image.writeUInt16LE(0x20b, optionalOffset);
  image.writeBigUInt64LE(0x140000000n, optionalOffset + 24);
  image.writeUInt32LE(0x1000, optionalOffset + 32);
  image.writeUInt32LE(0x200, optionalOffset + 36);
  image.writeUInt32LE(0x2000, optionalOffset + 56);
  image.writeUInt32LE(0x200, optionalOffset + 60);
  image.writeUInt16LE(3, optionalOffset + 68);
  image.writeUInt32LE(16, optionalOffset + 108);

  image.write('.rdata\0\0', sectionOffset, 'binary');
  image.writeUInt32LE(0x800, sectionOffset + 8);
  image.writeUInt32LE(sectionRva, sectionOffset + 12);
  image.writeUInt32LE(0x800, sectionOffset + 16);
  image.writeUInt32LE(sectionRawOffset, sectionOffset + 20);
  image.writeUInt32LE(0x40000040, sectionOffset + 36);

  if (imports.length) {
    image.writeUInt32LE(sectionRva, optionalOffset + 120);
    image.writeUInt32LE((imports.length + 1) * 20, optionalOffset + 124);
    let nameOffset = sectionRawOffset + 0x200;
    for (const [index, name] of imports.entries()) {
      const descriptorOffset = sectionRawOffset + index * 20;
      const nameRva = sectionRva + (nameOffset - sectionRawOffset);
      image.writeUInt32LE(nameRva, descriptorOffset + 12);
      image.write(`${name}\0`, nameOffset, 'ascii');
      nameOffset += Buffer.byteLength(name, 'ascii') + 1;
    }
  }

  if (extraText) {
    image.write(extraText, 0xc00, 'ascii');
  }
  return image;
}

function fixtureRoot(windowsContents = peFixture()) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-binaries-'));
  for (const platform of PLATFORMS) {
    const file = path.join(root, 'binaries', platform.dir, platform.exec);
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(
      file,
      platform.platform === 'win32' ? windowsContents : 'executable',
    );
  }
  return root;
}

test('validateBinaries: accepts a complete self-contained package', () => {
  assert.doesNotThrow(() => validateBinaries(fixtureRoot()));
});

test('validateBinaries: rejects a Windows binary that needs VCRUNTIME', () => {
  assert.throws(
    () => validateBinaries(fixtureRoot(peFixture(['VCRUNTIME140.dll']))),
    /imports VCRUNTIME140\.dll/,
  );
});

test('validateBinaries: rejects a Windows binary that needs release UCRT', () => {
  assert.throws(
    () => validateBinaries(fixtureRoot(peFixture(['ucrtbase.dll']))),
    /imports ucrtbase\.dll/,
  );
});

test('validateBinaries: rejects a Windows binary using the UCRT API set', () => {
  assert.throws(
    () =>
      validateBinaries(
        fixtureRoot(peFixture(['api-ms-win-crt-runtime-l1-1-0.dll'])),
      ),
    /imports api-ms-win-crt-runtime-l1-1-0\.dll/,
  );
});

test('runtime names outside the PE import table are accepted', () => {
  assert.doesNotThrow(() =>
    validateBinaries(
      fixtureRoot(peFixture([], 'documentation mentions VCRUNTIME140.dll')),
    ),
  );
});

test('findDynamicWindowsRuntime: detects imported names case-insensitively', () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-runtime-'));
  const binary = path.join(root, 'blink.exe');
  fs.writeFileSync(binary, peFixture(['vcruntime140.dll']));
  assert.strictEqual(findDynamicWindowsRuntime(binary), 'vcruntime140.dll');
});

test('listPeImports: reads only import-descriptor DLL names', () => {
  assert.deepStrictEqual(
    listPeImports(peFixture(['KERNEL32.dll'], 'MSVCP140.dll')),
    ['KERNEL32.dll'],
  );
});

test('validateBinaries: rejects incomplete packages', () => {
  const root = fixtureRoot();
  fs.unlinkSync(path.join(root, 'binaries', 'darwin-arm64', 'blink'));
  assert.throws(() => validateBinaries(root), /missing native binaries/);
});
