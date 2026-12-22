import { readFileSync } from "node:fs";

export const read = path => readFileSync(new URL("../../" + path, import.meta.url), "utf8");
export const script = name => read("ui/dist/" + name + ".js");
export const pageSource = name => read("static/pages/" + name + ".html") + script("pages/" + name);
