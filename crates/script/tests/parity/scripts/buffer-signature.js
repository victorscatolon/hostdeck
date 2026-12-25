const signature = CryptoJS.HmacSHA256("payload", "secret").toString(CryptoJS.enc.Hex);
pm.environment.set("signature", signature);
pm.environment.set("basic", "Basic " + btoa("user:pass"));
pm.environment.set("hex", Buffer.from("é").toString("hex"));
