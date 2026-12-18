import { migrate } from "./config.ts";

await migrate();
console.info("Skills catalog schema is ready.");
