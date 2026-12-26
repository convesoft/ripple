import { defineConfig } from "vitest/config";

export default defineConfig({
  // The root is the repository, where Vite would otherwise cache in `node_modules`.
  cacheDir: "target/vite",
  test: {
    include: ["packages/ripple/tests/**/*.test.ts"],
    // The tests change `process` and look for the processes below their own, so each file needs one.
    pool: "forks",
    isolate: true,
    // They build and run Rust projects, which takes as long as the machine needs.
    testTimeout: 0,
    hookTimeout: 0,
  },
});
