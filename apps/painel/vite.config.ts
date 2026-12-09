import { fileURLToPath } from 'node:url';
import react from '@vitejs/plugin-react';
import { defineConfig } from 'vitest/config';

const raizPainel = fileURLToPath(new URL('.', import.meta.url));

export default defineConfig({
  root: raizPainel,
  plugins: [react()],
  build: {
    outDir: 'dist',
    emptyOutDir: true,
  },
  test: {
    environment: 'jsdom',
    include: ['src/**/*.test.{ts,tsx}'],
    fsModuleCache: false,
  },
});
