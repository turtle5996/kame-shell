import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

// Components that need a page; everything else is tested by `node --test` in tests/.
export default defineConfig({
  plugins: [react()],
  test: { environment: "happy-dom", include: ["src/**/*.test.tsx"] },
});
