import "./styles/app.css";
import { render } from "@solidjs/web";

import { App } from "./app";

const root = document.querySelector("#root");
if (root) {
  render(() => <App />, root);
}
