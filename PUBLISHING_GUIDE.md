# Publishing Blink to npm

## Prerequisites

1. **npm account**: Create one at https://www.npmjs.com/signup
2. **Login to npm**: Run `npm login` and enter your credentials

## Option 1: Publish to npm Public Registry

### Steps:

1. **Update version** (currently 0.0.0):
   ```bash
   npm version patch  # Changes to 0.0.1
   # or
   npm version minor  # Changes to 0.1.0
   # or
   npm version major  # Changes to 1.0.0
   ```

2. **Publish to npm**:
   ```bash
   npm publish --access public
   ```
   Note: The `--access public` flag is required for scoped packages (@clype/blink)

3. **Install globally after publishing**:
   ```bash
   npm install -g @clype/blink
   ```

## Option 2: Local Installation (Without Publishing)

If you want to test locally before publishing:

```bash
# In the blink directory
npm pack  # Creates clype-blink-0.0.0.tgz

# Install globally from the tarball
npm install -g ./clype-blink-0.0.0.tgz
```

## Option 3: GitHub Packages

If you prefer to publish to GitHub Packages instead of npm:

1. **Update package.json** to add repository and publishConfig:
   ```json
   {
     "repository": {
       "type": "git",
       "url": "https://github.com/noodlemind/clype.git"
     },
     "publishConfig": {
       "registry": "https://npm.pkg.github.com"
     }
   }
   ```

2. **Create a GitHub Personal Access Token** with `write:packages` permission

3. **Login to GitHub Packages**:
   ```bash
   npm login --registry=https://npm.pkg.github.com
   # Username: YOUR_GITHUB_USERNAME
   # Password: YOUR_GITHUB_TOKEN
   ```

4. **Publish**:
   ```bash
   npm publish
   ```

## Option 4: Private npm Registry

If you want to keep it private but still use npm:

1. **Upgrade to npm Pro** (paid) for private packages
2. **Publish without the --access flag**:
   ```bash
   npm publish
   ```

## Testing Your Published Package

After publishing, test the installation:

```bash
# Uninstall any local version
npm uninstall -g @clype/blink

# Install from registry
npm install -g @clype/blink

# Test the command
blink --help
blink ++ "Test note from published package"
```

## Troubleshooting

1. **Name conflicts**: If @clype scope is taken, change the package name in package.json
2. **Permission errors**: Ensure you're logged in with `npm whoami`
3. **Build errors**: Run `npm run build` before publishing
4. **Missing files**: Check .npmignore to ensure necessary files are included

## Quick Start (Recommended)

For immediate use without publishing:

```bash
# Build and pack locally
npm run build
npm pack

# Install globally
npm install -g ./clype-blink-0.0.0.tgz

# Start using
blink ++ "My first note!"
```