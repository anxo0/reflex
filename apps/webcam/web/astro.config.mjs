import { defineConfig } from 'astro/config';

// Todo en archivos propios, nada escrito dentro de la página: así la cabecera de seguridad puede prohibir lo demás.
export default defineConfig({
  site: 'https://reflex-cam.soyjulian.dev',
  devToolbar: { enabled: false },
  build: { inlineStylesheets: 'never' },
  vite: { build: { assetsInlineLimit: 0 }, server: { fs: { allow: ['../../..'] } } },
});
