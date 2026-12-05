import { configDefaults, defineConfig, mergeConfig } from "vitest/config";
import viteConfig from "./vite.config";

// The current tests are pure logic: no simulated DOM is needed. scripts/ has its own tests for `node --test`.
export default mergeConfig(viteConfig, defineConfig({ test: { environment: "node", exclude: [...configDefaults.exclude, "scripts/**"] } }));
