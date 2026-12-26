import { site } from "../server/site.js";
export default { fetch: (request: Request) => site(request) };
