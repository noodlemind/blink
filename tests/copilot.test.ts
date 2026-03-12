import {
  CopilotProvider,
  getProvider,
  initProvider,
  resetProvider,
} from '../src/core/copilot';

describe('CopilotProvider', () => {
  afterEach(() => {
    resetProvider();
  });

  describe('module-level provider', () => {
    it('starts null', () => {
      expect(getProvider()).toBeNull();
    });

    it('initProvider creates provider when config is copilot', () => {
      initProvider({ activeNotebook: 'active', provider: 'copilot' });
      expect(getProvider()).toBeInstanceOf(CopilotProvider);
    });

    it('initProvider does not create provider when config is none', () => {
      initProvider({ activeNotebook: 'active', provider: 'none' });
      expect(getProvider()).toBeNull();
    });

    it('initProvider does not create provider when config omits provider', () => {
      initProvider({ activeNotebook: 'active' });
      expect(getProvider()).toBeNull();
    });

    it('resetProvider clears the provider', () => {
      initProvider({ activeNotebook: 'active', provider: 'copilot' });
      expect(getProvider()).not.toBeNull();
      resetProvider();
      expect(getProvider()).toBeNull();
    });
  });

  describe('CopilotProvider instance', () => {
    it('isAuthenticated returns false before auth', () => {
      const p = new CopilotProvider();
      expect(p.isAuthenticated()).toBe(false);
    });

    it('isAuthenticated returns true after setOAuthToken', () => {
      const p = new CopilotProvider();
      p.setOAuthToken('test-token');
      expect(p.isAuthenticated()).toBe(true);
    });

    it('startDeviceFlow throws without CLIENT_ID', async () => {
      const p = new CopilotProvider();
      await expect(p.startDeviceFlow()).rejects.toThrow('BLINK_COPILOT_CLIENT_ID not set');
    });

    it('embed throws when not authenticated', async () => {
      const p = new CopilotProvider();
      await expect(p.embed(['test'])).rejects.toThrow('Not authenticated');
    });

    it('embedSingle throws when not authenticated', async () => {
      const p = new CopilotProvider();
      await expect(p.embedSingle('test')).rejects.toThrow('Not authenticated');
    });
  });

  describe('CopilotProvider device flow with mocked fetch', () => {
    const originalFetch = globalThis.fetch;

    beforeEach(() => {
      jest.useFakeTimers();
    });

    afterEach(() => {
      globalThis.fetch = originalFetch;
      jest.useRealTimers();
    });

    it('pollForToken handles authorization_pending then succeeds', async () => {
      const p = new CopilotProvider();
      let callCount = 0;

      globalThis.fetch = jest.fn(async () => {
        callCount += 1;
        if (callCount <= 2) {
          return new Response(JSON.stringify({
            error: 'authorization_pending',
            error_description: 'waiting',
          }), { status: 200 });
        }
        return new Response(JSON.stringify({
          access_token: 'test-token-123',
        }), { status: 200 });
      }) as typeof fetch;

      const tokenPromise = p.pollForToken('device-code', 5);

      // Advance through 3 poll intervals
      for (let i = 0; i < 3; i += 1) {
        // eslint-disable-next-line no-await-in-loop
        await jest.advanceTimersByTimeAsync(5000);
      }

      const token = await tokenPromise;
      expect(token).toBe('test-token-123');
      expect(callCount).toBe(3);
    });

    it('pollForToken handles slow_down with extra delay', async () => {
      const p = new CopilotProvider();
      let callCount = 0;

      globalThis.fetch = jest.fn(async () => {
        callCount += 1;
        if (callCount === 1) {
          return new Response(JSON.stringify({
            error: 'slow_down',
            error_description: 'slow down',
          }), { status: 200 });
        }
        return new Response(JSON.stringify({
          access_token: 'test-token-456',
        }), { status: 200 });
      }) as typeof fetch;

      const tokenPromise = p.pollForToken('device-code', 5);

      // First poll interval + fetch
      await jest.advanceTimersByTimeAsync(5000);
      // Extra 5s slow_down delay
      await jest.advanceTimersByTimeAsync(5000);
      // Second poll interval
      await jest.advanceTimersByTimeAsync(5000);

      const token = await tokenPromise;
      expect(token).toBe('test-token-456');
    });

    it('pollForToken throws on unexpected error', async () => {
      const p = new CopilotProvider();

      globalThis.fetch = jest.fn(async () => new Response(JSON.stringify({
        error: 'access_denied',
        error_description: 'user denied',
      }), { status: 200 })) as typeof fetch;

      // Attach catch handler before advancing to prevent unhandled rejection
      const tokenPromise = p.pollForToken('device-code', 5).catch((e: Error) => e);
      await jest.advanceTimersByTimeAsync(5000);

      const err = await tokenPromise;
      expect(err).toBeInstanceOf(Error);
      expect((err as Error).message).toContain('OAuth error: access_denied');
    });
  });

  describe('CopilotProvider with mocked fetch', () => {
    const originalFetch = globalThis.fetch;

    afterEach(() => {
      globalThis.fetch = originalFetch;
    });

    it('embed calls Copilot API and returns embeddings', async () => {
      const p = new CopilotProvider();
      p.setOAuthToken('test-oauth-token');

      let callCount = 0;
      globalThis.fetch = jest.fn(async (url: string | URL | Request) => {
        const urlStr = typeof url === 'string' ? url : url.toString();
        callCount += 1;

        if (urlStr.includes('copilot_internal/v2/token')) {
          return new Response(JSON.stringify({
            token: 'copilot-bearer-token',
            expires_at: Math.floor(Date.now() / 1000) + 1800,
            refresh_in: 1500,
          }), { status: 200 });
        }

        if (urlStr.includes('/embeddings')) {
          return new Response(JSON.stringify({
            data: [
              { index: 0, embedding: [0.1, 0.2, 0.3] },
            ],
          }), { status: 200 });
        }

        return new Response('Not found', { status: 404 });
      }) as typeof fetch;

      const result = await p.embed(['hello world']);

      expect(callCount).toBe(2); // token exchange + embeddings
      expect(result).toHaveLength(1);
      expect(result[0]).toEqual([0.1, 0.2, 0.3]);
    });

    it('embed reuses cached token on subsequent calls', async () => {
      const p = new CopilotProvider();
      p.setOAuthToken('test-oauth-token');

      let tokenCalls = 0;
      globalThis.fetch = jest.fn(async (url: string | URL | Request) => {
        const urlStr = typeof url === 'string' ? url : url.toString();

        if (urlStr.includes('copilot_internal/v2/token')) {
          tokenCalls += 1;
          return new Response(JSON.stringify({
            token: 'copilot-bearer-token',
            expires_at: Math.floor(Date.now() / 1000) + 1800,
            refresh_in: 1500,
          }), { status: 200 });
        }

        if (urlStr.includes('/embeddings')) {
          return new Response(JSON.stringify({
            data: [{ index: 0, embedding: [0.1] }],
          }), { status: 200 });
        }

        return new Response('Not found', { status: 404 });
      }) as typeof fetch;

      await p.embed(['first']);
      await p.embed(['second']);

      // Token should only be fetched once (cached)
      expect(tokenCalls).toBe(1);
    });

    it('embed throws on API error', async () => {
      const p = new CopilotProvider();
      p.setOAuthToken('test-oauth-token');

      globalThis.fetch = jest.fn(async (url: string | URL | Request) => {
        const urlStr = typeof url === 'string' ? url : url.toString();

        if (urlStr.includes('copilot_internal/v2/token')) {
          return new Response(JSON.stringify({
            token: 'copilot-bearer-token',
            expires_at: Math.floor(Date.now() / 1000) + 1800,
            refresh_in: 1500,
          }), { status: 200 });
        }

        if (urlStr.includes('/embeddings')) {
          return new Response('Rate limited', { status: 429 });
        }

        return new Response('Not found', { status: 404 });
      }) as typeof fetch;

      await expect(p.embed(['test'])).rejects.toThrow('Embeddings request failed (429)');
    });

    it('embed sorts results by index', async () => {
      const p = new CopilotProvider();
      p.setOAuthToken('test-oauth-token');

      globalThis.fetch = jest.fn(async (url: string | URL | Request) => {
        const urlStr = typeof url === 'string' ? url : url.toString();

        if (urlStr.includes('copilot_internal/v2/token')) {
          return new Response(JSON.stringify({
            token: 'copilot-bearer-token',
            expires_at: Math.floor(Date.now() / 1000) + 1800,
            refresh_in: 1500,
          }), { status: 200 });
        }

        if (urlStr.includes('/embeddings')) {
          return new Response(JSON.stringify({
            data: [
              { index: 1, embedding: [0.4, 0.5] },
              { index: 0, embedding: [0.1, 0.2] },
            ],
          }), { status: 200 });
        }

        return new Response('Not found', { status: 404 });
      }) as typeof fetch;

      const result = await p.embed(['first', 'second']);
      expect(result[0]).toEqual([0.1, 0.2]); // index 0
      expect(result[1]).toEqual([0.4, 0.5]); // index 1
    });

    it('refreshCopilotToken throws on failure', async () => {
      const p = new CopilotProvider();
      p.setOAuthToken('test-oauth-token');

      globalThis.fetch = jest.fn(async () => new Response('Unauthorized', { status: 401 })) as typeof fetch;

      await expect(p.embed(['test'])).rejects.toThrow('Copilot token exchange failed: 401');
    });

    it('expandQuery returns parsed variants', async () => {
      const p = new CopilotProvider();
      p.setOAuthToken('test-oauth-token');

      globalThis.fetch = jest.fn(async (url: string | URL | Request) => {
        const urlStr = typeof url === 'string' ? url : url.toString();

        if (urlStr.includes('copilot_internal/v2/token')) {
          return new Response(JSON.stringify({
            token: 'copilot-bearer-token',
            expires_at: Math.floor(Date.now() / 1000) + 1800,
            refresh_in: 1500,
          }), { status: 200 });
        }

        if (urlStr.includes('/chat/completions')) {
          return new Response(JSON.stringify({
            choices: [{
              message: { content: '["k8s pods", "container orchestration", "deployment"]' },
            }],
          }), { status: 200 });
        }

        return new Response('Not found', { status: 404 });
      }) as typeof fetch;

      const result = await p.expandQuery('kubernetes');
      expect(result).toEqual(['k8s pods', 'container orchestration', 'deployment']);
    });

    it('expandQuery returns original query on API error', async () => {
      const p = new CopilotProvider();
      p.setOAuthToken('test-oauth-token');

      globalThis.fetch = jest.fn(async (url: string | URL | Request) => {
        const urlStr = typeof url === 'string' ? url : url.toString();

        if (urlStr.includes('copilot_internal/v2/token')) {
          return new Response(JSON.stringify({
            token: 'copilot-bearer-token',
            expires_at: Math.floor(Date.now() / 1000) + 1800,
            refresh_in: 1500,
          }), { status: 200 });
        }

        if (urlStr.includes('/chat/completions')) {
          return new Response('Server error', { status: 500 });
        }

        return new Response('Not found', { status: 404 });
      }) as typeof fetch;

      const result = await p.expandQuery('kubernetes');
      expect(result).toEqual(['kubernetes']);
    });

    it('expandQuery returns original query on invalid JSON', async () => {
      const p = new CopilotProvider();
      p.setOAuthToken('test-oauth-token');

      globalThis.fetch = jest.fn(async (url: string | URL | Request) => {
        const urlStr = typeof url === 'string' ? url : url.toString();

        if (urlStr.includes('copilot_internal/v2/token')) {
          return new Response(JSON.stringify({
            token: 'copilot-bearer-token',
            expires_at: Math.floor(Date.now() / 1000) + 1800,
            refresh_in: 1500,
          }), { status: 200 });
        }

        if (urlStr.includes('/chat/completions')) {
          return new Response(JSON.stringify({
            choices: [{ message: { content: 'not json' } }],
          }), { status: 200 });
        }

        return new Response('Not found', { status: 404 });
      }) as typeof fetch;

      const result = await p.expandQuery('kubernetes');
      expect(result).toEqual(['kubernetes']);
    });

    it('expandQuery limits to 3 variants', async () => {
      const p = new CopilotProvider();
      p.setOAuthToken('test-oauth-token');

      globalThis.fetch = jest.fn(async (url: string | URL | Request) => {
        const urlStr = typeof url === 'string' ? url : url.toString();

        if (urlStr.includes('copilot_internal/v2/token')) {
          return new Response(JSON.stringify({
            token: 'copilot-bearer-token',
            expires_at: Math.floor(Date.now() / 1000) + 1800,
            refresh_in: 1500,
          }), { status: 200 });
        }

        if (urlStr.includes('/chat/completions')) {
          return new Response(JSON.stringify({
            choices: [{
              message: { content: '["a", "b", "c", "d", "e"]' },
            }],
          }), { status: 200 });
        }

        return new Response('Not found', { status: 404 });
      }) as typeof fetch;

      const result = await p.expandQuery('kubernetes');
      expect(result).toHaveLength(3);
    });
  });
});
