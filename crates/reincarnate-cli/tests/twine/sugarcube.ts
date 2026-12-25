import { Element } from "./dom";

const { createSugarCubeRuntime } = await import("./out/runtime/sugarcube/runtime");
const { passage_Start, passage_Hall, passage_Cellar } = await import("./out/Small SugarCube");

const rt = createSugarCubeRuntime();
rt.Navigation.passages.set("Start", passage_Start).set("Hall", passage_Hall);
// The runtime does not implement what surrounds a passage, so each is drawn on its own.
for (const passage of [passage_Start, passage_Hall, passage_Cellar]) {
  const page = new Element("div");
  rt.Output.pushBuffer();
  passage(rt);
  page.appendChild(rt.Output.popBuffer() as never);
  console.log(page.outerHTML);
}
