pm.test("bad json", () => { pm.expect(() => JSON.parse("{bad")).to.throw(SyntaxError); });
pm.test("sdk", () => { const { Response } = require("postman-collection"); new Response({ body: "<html>" }).json(); });
