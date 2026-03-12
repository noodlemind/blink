import type { UserConfig } from './config';

// Register your own GitHub OAuth App at https://github.com/settings/applications/new
// Scopes: read:user
const CLIENT_ID = process.env.BLINK_COPILOT_CLIENT_ID ?? '';
const DEVICE_CODE_URL = 'https://github.com/login/device/code';
const TOKEN_URL = 'https://github.com/login/oauth/access_token';
const COPILOT_TOKEN_URL = 'https://api.github.com/copilot_internal/v2/token';
const EMBEDDINGS_URL = 'https://api.githubcopilot.com/embeddings';
const CHAT_URL = 'https://api.githubcopilot.com/chat/completions';
const EDITOR_VERSION = 'Blink/0.1';
const INTEGRATION_ID = 'blink-cli';
const EMBEDDING_MODEL = 'text-embedding-3-small';
const EMBEDDING_DIMENSIONS = 384;

export interface DeviceCodeResponse {
  device_code: string;
  user_code: string;
  verification_uri: string;
  expires_in: number;
  interval: number;
}

interface CopilotTokenResponse {
  token: string;
  expires_at: number;
  refresh_in: number;
}

interface EmbeddingResponse {
  data: Array<{ embedding: number[]; index: number }>;
}

interface ChatCompletionResponse {
  choices: Array<{ message: { content: string } }>;
}

export class CopilotProvider {
  private oauthToken: string | null = null;

  private copilotToken: string | null = null;

  private copilotTokenExpiresAt = 0;

  // eslint-disable-next-line class-methods-use-this
  public async startDeviceFlow(): Promise<DeviceCodeResponse> {
    if (!CLIENT_ID) {
      throw new Error(
        'BLINK_COPILOT_CLIENT_ID not set. Register a GitHub OAuth App and set the env var.',
      );
    }

    const res = await fetch(DEVICE_CODE_URL, {
      method: 'POST',
      headers: {
        'Content-Type': 'application/json',
        Accept: 'application/json',
      },
      body: JSON.stringify({ client_id: CLIENT_ID, scope: 'read:user' }),
    });

    if (!res.ok) {
      throw new Error(`Device code request failed: ${res.status}`);
    }

    return res.json() as Promise<DeviceCodeResponse>;
  }

  public async pollForToken(deviceCode: string, interval: number): Promise<string> {
    const pollInterval = Math.max(interval, 5) * 1000;

    // eslint-disable-next-line no-constant-condition
    while (true) {
      // eslint-disable-next-line no-await-in-loop
      await new Promise((resolve) => { setTimeout(resolve, pollInterval); });

      // eslint-disable-next-line no-await-in-loop
      const res = await fetch(TOKEN_URL, {
        method: 'POST',
        headers: {
          'Content-Type': 'application/json',
          Accept: 'application/json',
        },
        body: JSON.stringify({
          client_id: CLIENT_ID,
          device_code: deviceCode,
          grant_type: 'urn:ietf:params:oauth:grant-type:device_code',
        }),
      });

      // eslint-disable-next-line no-await-in-loop
      const body = await res.json() as Record<string, string>;

      if (body.access_token) {
        this.oauthToken = body.access_token;
        return body.access_token;
      }

      if (body.error === 'slow_down') {
        // eslint-disable-next-line no-await-in-loop
        await new Promise((resolve) => { setTimeout(resolve, 5000); });
      } else if (body.error !== 'authorization_pending') {
        throw new Error(`OAuth error: ${body.error} — ${body.error_description}`);
      }
    }
  }

  public setOAuthToken(token: string): void {
    this.oauthToken = token;
  }

  private async refreshCopilotToken(): Promise<string> {
    if (!this.oauthToken) {
      throw new Error('Not authenticated. Run device flow first.');
    }

    const res = await fetch(COPILOT_TOKEN_URL, {
      headers: {
        Authorization: `token ${this.oauthToken}`,
        'Editor-Version': EDITOR_VERSION,
        Accept: 'application/json',
      },
    });

    if (!res.ok) {
      throw new Error(`Copilot token exchange failed: ${res.status}`);
    }

    const body = await res.json() as CopilotTokenResponse;
    this.copilotToken = body.token;
    this.copilotTokenExpiresAt = body.expires_at * 1000;
    return body.token;
  }

  private async getCopilotToken(): Promise<string> {
    if (this.copilotToken && Date.now() < this.copilotTokenExpiresAt - 60_000) {
      return this.copilotToken;
    }
    return this.refreshCopilotToken();
  }

  public async embed(texts: string[]): Promise<number[][]> {
    const token = await this.getCopilotToken();

    const res = await fetch(EMBEDDINGS_URL, {
      method: 'POST',
      headers: {
        Authorization: `Bearer ${token}`,
        'Content-Type': 'application/json',
        'Copilot-Integration-Id': INTEGRATION_ID,
        'Editor-Version': EDITOR_VERSION,
      },
      body: JSON.stringify({
        model: EMBEDDING_MODEL,
        input: texts,
        dimensions: EMBEDDING_DIMENSIONS,
      }),
    });

    if (!res.ok) {
      const errText = await res.text();
      throw new Error(`Embeddings request failed (${res.status}): ${errText}`);
    }

    const body = await res.json() as EmbeddingResponse;
    return body.data
      .sort((a, b) => a.index - b.index)
      .map((d) => d.embedding);
  }

  public async embedSingle(text: string): Promise<number[]> {
    const results = await this.embed([text]);
    return results[0];
  }

  public async expandQuery(query: string): Promise<string[]> {
    const token = await this.getCopilotToken();

    const res = await fetch(CHAT_URL, {
      method: 'POST',
      headers: {
        Authorization: `Bearer ${token}`,
        'Content-Type': 'application/json',
        'Copilot-Integration-Id': INTEGRATION_ID,
        'Editor-Version': EDITOR_VERSION,
      },
      body: JSON.stringify({
        model: 'gpt-4o-mini',
        messages: [
          {
            role: 'system',
            content: 'Generate 3 alternative search queries for a personal note search. Return ONLY a JSON array of strings, no explanation.',
          },
          { role: 'user', content: query },
        ],
        max_tokens: 200,
        temperature: 0.7,
      }),
    });

    if (!res.ok) {
      return [query];
    }

    const body = await res.json() as ChatCompletionResponse;
    const content = body.choices[0]?.message?.content ?? '';

    try {
      const variants = JSON.parse(content) as string[];
      if (Array.isArray(variants)) {
        return variants.slice(0, 3);
      }
    } catch {
      // Failed to parse — return original
    }

    return [query];
  }

  public isAuthenticated(): boolean {
    return this.oauthToken !== null;
  }
}

let provider: CopilotProvider | null = null;

export function getProvider(): CopilotProvider | null {
  return provider;
}

export function initProvider(config: UserConfig): void {
  if (config.provider === 'copilot') {
    provider = new CopilotProvider();
  }
}

export function resetProvider(): void {
  provider = null;
}
