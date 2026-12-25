import { fileURLToPath } from 'node:url';
import react from '@vitejs/plugin-react';
import { defineConfig } from 'vitest/config';

const raizEditor = fileURLToPath(new URL('.', import.meta.url));

export default defineConfig({
  root: raizEditor,
  plugins: [react()],
  build: {
    outDir: 'dist',
    emptyOutDir: true,
  },
  test: {
    environment: 'jsdom',
    include: ['src/**/*.test.{ts,tsx}'],
    fsModuleCache: false,
    testTimeout: 20_000,
  },
});
