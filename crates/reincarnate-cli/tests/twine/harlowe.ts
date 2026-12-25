import { Element } from "./dom";

const { createHarloweRuntime } = await import("./out/runtime/harlowe/runtime");
const { passage_Start, passage_Hall, passage_Cellar } = await import("./out/Small Harlowe");

const rt = createHarloweRuntime();
rt.Navigation.passages.set("Start", passage_Start).set("Hall", passage_Hall);
rt.Navigation.passages.set("Cellar", passage_Cellar);
const story = new Element("tw-story");
rt.Navigation.container = story as never;

function show(): void {
  const passage = story.find("tw-passage")!;
  passage.removeChild(passage.find("tw-sidebar")!);
  console.log(passage.outerHTML);
}

// `HarloweRuntime.start` refuses to start a story (it does not resume a session).
rt.Navigation.goto("Start");
show();
story.find("tw-link")!.click();
show();
rt.Navigation.goto("Cellar");
show();
