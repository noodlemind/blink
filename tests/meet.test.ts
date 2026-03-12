import Meet from '../src/commands/meet';
import * as session from '../src/core/session';

describe('meet command', () => {
  it('delegates to startSession with provided title', async () => {
    const spy = jest.spyOn(session, 'startSession').mockResolvedValue({} as any);
    await Meet.run(['start', 'Scrum']);
    expect(spy).toHaveBeenCalledWith('Scrum');
  });

  it('defaults the title to untitled', async () => {
    const spy = jest.spyOn(session, 'startSession').mockResolvedValue({} as any);
    await Meet.run(['start']);
    expect(spy).toHaveBeenCalledWith('untitled');
  });

  it('handles startSession errors', async () => {
    const spy = jest
      .spyOn(session, 'startSession')
      .mockRejectedValue(new Error('test'));
    await expect(Meet.run(['start', 'Test'])).rejects.toThrow('test');
    spy.mockRestore();
  });

  it('rejects unknown subcommands', async () => {
    await expect(Meet.run(['stop'])).rejects.toThrow('Unknown subcommand: stop');
  });
});
