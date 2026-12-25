#!/usr/bin/env -S python3 -I
"""Write telos.vsix, the extension as one file that VS Code installs. It's a zip with two lists of what is in there."""
import json
from pathlib import Path
from xml.sax.saxutils import escape, quoteattr
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

HERE = Path(__file__).resolve().parent
FILES = ["package.json", "extension.js", "language-configuration.json", "telos.tmLanguage.json", "README.md"]
TYPES = {".json": "application/json", ".js": "application/javascript", ".md": "text/markdown", ".vsixmanifest": "text/xml"}

about = json.loads((HERE / "package.json").read_text(encoding="utf-8"))
MANIFEST = f"""<?xml version="1.0" encoding="utf-8"?>
<PackageManifest Version="2.0.0" xmlns="http://schemas.microsoft.com/developer/vsx-schema/2011">
  <Metadata>
    <Identity Language="en-US" Id={quoteattr(about["name"])} Version={quoteattr(about["version"])} Publisher={quoteattr(about["publisher"])}/>
    <DisplayName>{escape(about["displayName"])}</DisplayName>
    <Description xml:space="preserve">{escape(about["description"])}</Description>
    <Categories>{escape(",".join(about["categories"]))}</Categories>
    <Properties>
      <Property Id="Microsoft.VisualStudio.Code.Engine" Value={quoteattr(about["engines"]["vscode"])}/>
    </Properties>
  </Metadata>
  <Installation><InstallationTarget Id="Microsoft.VisualStudio.Code"/></Installation>
  <Dependencies/>
  <Assets>
    <Asset Type="Microsoft.VisualStudio.Code.Manifest" Path="extension/package.json" Addressable="true"/>
    <Asset Type="Microsoft.VisualStudio.Services.Content.Details" Path="extension/README.md" Addressable="true"/>
  </Assets>
</PackageManifest>
"""
CONTENT = '<?xml version="1.0" encoding="utf-8"?>\n<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">{}</Types>\n'.format(
    "".join(f'<Default Extension="{e}" ContentType="{t}"/>' for e, t in TYPES.items()))

target = HERE / "telos.vsix"
with ZipFile(target, "w", ZIP_DEFLATED) as out:
    def add(name, data): out.writestr(ZipInfo(name), data, ZIP_DEFLATED)  # without the time, so that it's the same each time
    add("extension.vsixmanifest", MANIFEST)
    add("[Content_Types].xml", CONTENT)
    for name in FILES: add(f"extension/{name}", (HERE / name).read_bytes())
print(f"wrote {target}\nnext: code --install-extension {target}")
