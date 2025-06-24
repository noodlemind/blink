import Meet from '../src/commands/meet';
import * as session from '../src/core/session';

describe('meet command', () => {
  it('delegates to startSession with provided title', async () => {
    const spy = jest.spyOn(session, 'startSession').mockResolvedValue({} as any);
    await Meet.run(['start', 'Scrum']);
    expect(spy).toHaveBeenCalledWith('Scrum');
  });
});
