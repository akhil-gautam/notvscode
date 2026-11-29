#!/usr/bin/env python3
# Run from the repository root: python3 -I scripts/gen_info_plist.py > packaging/macos/Info.plist
# Generates packaging/macos/Info.plist from VS Code 1.143.0's Info.plist (read only):
# its document types and Kind names (T6-01, T6-03), minus the per-type icons, plus
# LSHandlerRank Alternate (AM-7E-C1-1) and the registry's extensions VS Code does not list.
import plistlib, sys
vs = plistlib.load(open('/Applications/Visual Studio Code.app/Contents/Info.plist', 'rb'))
assert vs['CFBundleShortVersionString'] == '1.143.0'
docs = []
for t in vs['CFBundleDocumentTypes']:
    name = t['CFBundleTypeName']
    if name == 'Visual Studio Code document':
        name = 'notvscode document'
    d = {'CFBundleTypeName': name, 'CFBundleTypeRole': t['CFBundleTypeRole'],
         'CFBundleTypeOSTypes': t['CFBundleTypeOSTypes'],
         'CFBundleTypeExtensions': t.get('CFBundleTypeExtensions', [])}
    if 'LSItemContentTypes' in t:
        d['LSItemContentTypes'] = t['LSItemContentTypes']
    d['LSHandlerRank'] = 'Alternate'
    docs.append(d)
# nv_syntax's TypeScript also takes mts and cts; VS Code's plist lists only ts.
folder = docs.pop()
assert folder['CFBundleTypeName'] == 'Folder'
docs.append({'CFBundleTypeName': 'TypeScript document', 'CFBundleTypeRole': 'Editor',
             'CFBundleTypeOSTypes': ['TEXT', 'utxt', 'TUTX', '****'],
             'CFBundleTypeExtensions': ['mts', 'cts'], 'LSHandlerRank': 'Alternate'})
docs.append(folder)
p = {
    'CFBundleDisplayName': 'notvscode',
    'CFBundleName': 'notvscode',
    'CFBundleExecutable': 'notvscode',
    'CFBundleIdentifier': 'dev.notvscode.app',
    'CFBundleIconFile': 'notvscode.icns',
    'CFBundlePackageType': 'APPL',
    'CFBundleInfoDictionaryVersion': '6.0',
    'CFBundleShortVersionString': '@VERSION@',
    'CFBundleVersion': '@BUILD@',
    'LSMinimumSystemVersion': '12.0',
    'LSApplicationCategoryType': 'public.app-category.developer-tools',
    'NSHighResolutionCapable': True,
    'NSSupportsAutomaticGraphicsSwitching': True,
    'NSRequiresAquaSystemAppearance': False,
    'NSQuitAlwaysKeepsWindows': False,
    'CFBundleURLTypes': [{'CFBundleTypeRole': 'Viewer', 'CFBundleURLName': 'notvscode',
                          'CFBundleURLSchemes': ['notvscode']}],
    'CFBundleDocumentTypes': docs,
}
sys.stdout.buffer.write(plistlib.dumps(p, sort_keys=False))
