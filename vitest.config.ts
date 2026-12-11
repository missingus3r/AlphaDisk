import { defineConfig, mergeConfig } from "vitest/config";
import viteConfig from "./vite.config";

// The current tests are pure logic: no simulated DOM is needed. The environment stays Vitest's default (`node`)
// without naming it: an explicit `node` makes @solidjs/vite-plugin resolve Solid's server build, and the tests
// must run the same reactive runtime as the app (the browser build, where writes land on the next flush).
export default mergeConfig(viteConfig, defineConfig({ test: {} }));
