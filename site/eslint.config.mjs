import { defineConfig, globalIgnores } from "eslint/config";
import nextVitals from "eslint-config-next/core-web-vitals";
import nextTs from "eslint-config-next/typescript";

export default defineConfig([
  ...nextVitals,
  ...nextTs,
  globalIgnores([".next/**", ".cache/**", "next-env.d.ts"]),
  {
    // No next/image (no sharp on the server). Pictures are plain <img> and
    // <picture>, sized and cut by the assets step.
    rules: { "@next/next/no-img-element": "off" },
  },
]);
