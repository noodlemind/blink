/** @typedef {{ artifact: string; execName: string }} PlatformAsset */

/** @returns {PlatformAsset | null} */
function getPlatformAsset() {
  const { platform, arch } = process;

  if (platform === 'linux' && arch === 'x64') {
    return { artifact: 'blink-linux-x86_64', execName: 'blink' };
  }
  if (platform === 'darwin' && arch === 'arm64') {
    return { artifact: 'blink-macos-arm64', execName: 'blink' };
  }
  if (platform === 'darwin' && arch === 'x64') {
    return { artifact: 'blink-macos-x86_64', execName: 'blink' };
  }
  if (platform === 'win32' && arch === 'x64') {
    return { artifact: 'blink-windows-x86_64.exe', execName: 'blink.exe' };
  }

  return null;
}

module.exports = { getPlatformAsset };
