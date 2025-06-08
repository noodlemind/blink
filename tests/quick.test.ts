import Quick from '../src/commands/quick';
import * as quickCore from '../src/core/quick';

describe('quick command', () => {
  it('passes concatenated args to quickCapture', async () => {
    const spy = jest.spyOn(quickCore, 'quickCapture').mockResolvedValue();

    await Quick.run(['hello', 'world']);

    expect(spy).toHaveBeenCalledWith('hello world');
  });
});
