import type { Config } from 'jest';

const config: Config = {
  preset: 'ts-jest',
  testEnvironment: 'node',
  coverageThreshold: {
    global: {
      branches: 87,
      functions: 90,
      lines: 90,
      statements: 90,
    },
  },
};

export default config;
