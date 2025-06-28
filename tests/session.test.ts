import SessionContext from '../src/core/session';

describe('SessionContext', () => {
  it('handles todo, tag, link modifications', () => {
    const ctx = new SessionContext('Test');
    ctx.handleLine('first line');
    ctx.handleLine('/todo');
    expect(ctx.buffer[0]).toBe('- [ ] first line');

    ctx.handleLine('/tag important');
    expect(ctx.buffer[0]).toBe('- [ ] first line #important');

    ctx.handleLine('/link Foo');
    expect(ctx.buffer[0]).toBe('- [ ] first line #important [[Foo]]');
  });

  it('finalizes on /end', () => {
    const ctx = new SessionContext('T');
    ctx.handleLine('x');
    const result = ctx.handleLine('/end');
    expect(result).toBe('end');
    expect(ctx.active).toBe(false);
  });

  it('cancels and clears buffer on /cancel', () => {
    const ctx = new SessionContext('T');
    ctx.handleLine('x');
    const result = ctx.handleLine('/cancel');
    expect(result).toBe('cancel');
    expect(ctx.active).toBe(false);
    expect(ctx.buffer).toHaveLength(0);
  });
});
