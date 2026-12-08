#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::undocumented_unsafe_blocks,
        clippy::indexing_slicing,
        clippy::string_slice,
        clippy::clone_on_ref_ptr
    )
)]

use std::fs;
use std::path::Path;
use std::process;

const HTML_TEMPLATE: &str = r##"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="UTF-8">
  <meta name="viewport" content="width=device-width, initial-scale=1.0">
  <title>sinkaroid/matoi Documentation</title>
  <link rel="stylesheet" type="text/css" href="https://unpkg.com/swagger-ui-dist@5.11.0/swagger-ui.css" />
  <link href="https://fonts.googleapis.com/css2?family=Poppins:wght@300;400;500;600;700&display=swap" rel="stylesheet">
  <style>
    body, input, button { margin: 0; padding: 0; font-family: 'Poppins', sans-serif; }
    body { background-color: #fafafa; }
    .swagger-ui, .swagger-ui * { font-family: 'Poppins', sans-serif !important; }
    .swagger-ui .model-title { word-break: break-all; overflow-wrap: anywhere; }
    .swagger-ui .opblock .opblock-summary-path { max-width: 100%; word-break: break-all; overflow-wrap: anywhere; }
    .swagger-ui table { display: block; overflow-x: auto; }
    #matoi-settings {
      padding: 16px 24px;
      background: #ffffff;
      border-bottom: 1px solid #eaeaea;
      display: flex;
      flex-wrap: wrap;
      gap: 12px;
      align-items: center;
      justify-content: center;
      box-shadow: 0 1px 3px rgba(0,0,0,0.04);
    }
    #matoi-settings strong { font-size: 15px; color: #333; margin-right: 8px; }
    #matoi-settings input {
      padding: 8px 12px;
      border: 1px solid #e1e4e8;
      border-radius: 6px;
      font-size: 14px;
      outline: none;
      transition: all 0.2s ease;
      background-color: #f6f8fa;
    }
    #matoi-settings input:focus {
      border-color: #0366d6;
      box-shadow: 0 0 0 3px rgba(3, 102, 214, 0.3);
      background-color: #fff;
    }
    #matoi-settings button {
      padding: 8px 16px;
      background: #2ea44f;
      color: white;
      border: 1px solid rgba(27, 31, 35, 0.15);
      border-radius: 6px;
      cursor: pointer;
      font-size: 14px;
      font-weight: 500;
      transition: all 0.2s ease;
    }
    #matoi-settings button:hover { background: #2c974b; }
    #matoi-settings button:active { background: #298e46; box-shadow: inset 0 1px 0 rgba(22, 38, 43, 0.2); }
    @media (max-width: 600px) {
      #matoi-settings { flex-direction: column; align-items: stretch; }
      #matoi-settings input, #matoi-settings button { width: 100% !important; box-sizing: border-box; }
    }
    .swagger-ui .topbar { display: none; }
  </style>
</head>
<body>
  <div id="matoi-settings">
    <input type="text" id="api-url" placeholder="e.g. http://localhost:3000" value="http://localhost:3000" style="width: 250px;" />
    <input type="text" id="api-key" placeholder="API Key" value="" />
    <button onclick="renderSwagger()">Apply Settings</button>
  </div>
  <div id="swagger-ui"></div>
  <script src="https://unpkg.com/swagger-ui-dist@5.11.0/swagger-ui-bundle.js"></script>
  <script src="https://unpkg.com/swagger-ui-dist@5.11.0/swagger-ui-standalone-preset.js"></script>
  <script>
    const specData = __SWAGGER_JSON__;

    function renderSwagger() {
      if (!specData) return;
      const apiUrl = document.getElementById('api-url').value;
      let urlObj;
      try {
        urlObj = new URL(apiUrl);
      } catch (err) {
        alert("Invalid URL format. Please include http:// or https://");
        return;
      }
      const spec = JSON.parse(JSON.stringify(specData));
      spec.host = urlObj.host;
      spec.schemes = [urlObj.protocol.replace(':', '')];
      spec.basePath = urlObj.pathname === '/' ? '' : urlObj.pathname;
      window.ui = SwaggerUIBundle({
        spec: spec,
        dom_id: '#swagger-ui',
        deepLinking: true,
        presets: [SwaggerUIBundle.presets.apis, SwaggerUIStandalonePreset],
        plugins: [SwaggerUIBundle.plugins.DownloadUrl],
        layout: "StandaloneLayout",
        requestInterceptor: function(req) {
          const key = document.getElementById('api-key').value;
          if (key) req.headers['Authorization'] = 'Bearer ' + key;
          return req;
        }
      });
    }
    window.onload = function() { renderSwagger(); };
  </script>
</body>
</html>
"##;

fn render_docs_html(swagger_json: &str) -> String {
    HTML_TEMPLATE.replace("__SWAGGER_JSON__", swagger_json)
}

fn main() {
    let docs_dir = Path::new("docs");
    let swagger_path = docs_dir.join("swagger.json");
    let index_path = docs_dir.join("index.html");

    let swagger_json = match fs::read_to_string(&swagger_path) {
        Ok(content) => content,
        Err(err) => {
            eprintln!("Failed to read {}: {err}", swagger_path.display());
            process::exit(1);
        }
    };

    let output = render_docs_html(&swagger_json);
    if let Err(err) = fs::write(&index_path, output) {
        eprintln!("Failed to write {}: {err}", index_path.display());
        process::exit(1);
    }

    println!("Successfully generated {}", index_path.display());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_swagger_json_into_template() {
        let html = render_docs_html(r#"{"swagger":"2.0"}"#);
        assert!(html.contains(r#"const specData = {"swagger":"2.0"};"#));
        assert!(!html.contains("__SWAGGER_JSON__"));
    }
}
