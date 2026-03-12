import { readCommandNames, resolveStartupAction } from '../src/core/startup';
import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';

describe('startup routing', () => {
  const commands = new Set(['block', 'meet', 'flush', 'quick']);

  it('opens the prompt for interactive bare blink', () => {
    expect(resolveStartupAction([], true, true, commands)).toEqual({
      mode: 'prompt',
    });
  });

  it('captures piped stdin once when no args are provided', () => {
    expect(resolveStartupAction([], false, true, commands)).toEqual({
      mode: 'pipe',
    });
  });

  it('fails bare interactive startup when stdout is not a tty', () => {
    expect(resolveStartupAction([], true, false, commands)).toEqual({
      mode: 'error',
      error: 'interactive prompt requires a TTY',
    });
  });

  it('routes known commands through oclif', () => {
    expect(resolveStartupAction(['meet', 'start'], true, true, commands)).toEqual({
      mode: 'command',
    });
  });

  it('routes built-in flags through oclif', () => {
    expect(resolveStartupAction(['--help'], true, true, commands)).toEqual({
      mode: 'command',
    });
  });

  it('keeps ambiguous command-like note text as a quick capture', () => {
    expect(resolveStartupAction(['meet', 'with', 'product'], true, true, commands)).toEqual({
      mode: 'quick',
      noteText: 'meet with product',
    });
    expect(resolveStartupAction(['-', '[', ']', 'buy', 'milk'], true, true, commands)).toEqual({
      mode: 'quick',
      noteText: '- [ ] buy milk',
    });
  });

  it('treats bare args as a quick capture', () => {
    expect(resolveStartupAction(['ship', 'this'], true, true, commands)).toEqual({
      mode: 'quick',
      noteText: 'ship this',
    });
  });

  it('rejects bare args combined with piped stdin', () => {
    expect(resolveStartupAction(['ship', 'this'], false, true, commands)).toEqual({
      mode: 'error',
      error: 'cannot combine bare note arguments with piped stdin',
    });
  });

  it('includes built-in commands when command files are missing', () => {
    const builtins = readCommandNames('/definitely/missing');
    expect(builtins.has('help')).toBe(true);
    expect(builtins.has('--version')).toBe(true);
  });

  it('reads command names from a command directory', () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'blink-startup-'));
    try {
      fs.writeFileSync(path.join(dir, 'search.ts'), '');
      fs.writeFileSync(path.join(dir, 'query.js'), '');
      fs.writeFileSync(path.join(dir, 'README.md'), '');

      const names = readCommandNames(dir);
      expect(names.has('search')).toBe(true);
      expect(names.has('query')).toBe(true);
      expect(names.has('README')).toBe(false);
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});
