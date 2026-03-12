import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';

export interface UserConfig {
  activeNotebook: string;
  provider?: 'copilot' | 'none';
}

export const defaultConfig: UserConfig = {
  activeNotebook: 'active',
};

export class ConfigService {
  private static instanceRef: ConfigService;

  private configPath: string;

  private constructor() {
    const home = process.env.BLINK_HOME ?? path.join(os.homedir(), 'blink');
    this.configPath = path.join(home, 'config.json');
    this.config = defaultConfig;
  }

  public static get instance(): ConfigService {
    if (!ConfigService.instanceRef) {
      ConfigService.instanceRef = new ConfigService();
    }
    return ConfigService.instanceRef;
  }

  public config: UserConfig;

  public load(): UserConfig {
    try {
      const raw = fs.readFileSync(this.configPath, 'utf8');
      const parsed = JSON.parse(raw);
      this.config = { ...defaultConfig, ...parsed };
    } catch {
      this.config = defaultConfig;
    }
    return this.config;
  }
}

export default ConfigService;
