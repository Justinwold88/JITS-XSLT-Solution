import { init, installPolyfill, JitsXsltProcessor, preloadXsltResources } from "./index.js";

await init();
installPolyfill();

export { init, installPolyfill, JitsXsltProcessor, preloadXsltResources };
export default JitsXsltProcessor;
