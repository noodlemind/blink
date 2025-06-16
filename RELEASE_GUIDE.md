# Release Guide for Blink CLI

## Automated Publishing with GitHub Actions

The project now includes automated publishing to GitHub Packages (and optionally npm) through GitHub Actions.

## Release Methods

### 1. Tag-based Release (Recommended)

Create and push a version tag to automatically trigger publishing:

```bash
# Update version in package.json
npm version patch  # 0.1.0 → 0.1.1
# or
npm version minor  # 0.1.0 → 0.2.0
# or  
npm version major  # 0.1.0 → 1.0.0

# Push the tag (this triggers the workflow)
git push origin --tags
```

This will:
- ✅ Run tests and build
- ✅ Publish to GitHub Packages as `@noodlemind/blink`
- ✅ Create a GitHub Release with changelog
- ✅ Attach the package tarball to the release

### 2. GitHub Release

Create a release through the GitHub UI:

1. Go to your repository → Releases → "Create a new release"
2. Choose or create a tag (e.g., `v0.1.1`)
3. Fill in release title and description
4. Click "Publish release"

This triggers the same automated workflow.

### 3. Manual Workflow Dispatch

You can manually trigger publishing from the Actions tab:

1. Go to Actions → "Publish Package"
2. Click "Run workflow"
3. Choose registry: `github`, `npm`, or `both`
4. Click "Run workflow"

## Installation After Publishing

### From GitHub Packages

```bash
# Configure npm to use GitHub Packages for @noodlemind scope
echo "@noodlemind:registry=https://npm.pkg.github.com" >> ~/.npmrc

# Install globally
npm install -g @noodlemind/blink
```

### From npm (if published there)

```bash
npm install -g @clype/blink
```

## Publishing to npm Registry

To also publish to the public npm registry, you need to:

1. **Add npm token** to repository secrets:
   - Go to Repository Settings → Secrets and Variables → Actions
   - Add `NPM_TOKEN` with your npm publish token

2. **Use manual workflow** and select "npm" or "both" as registry

## Repository Secrets Required

### GitHub Packages (Automatic)
- `GITHUB_TOKEN` - Automatically provided by GitHub Actions

### npm Publishing (Optional)
- `NPM_TOKEN` - Your npm access token with publish permissions

## Workflow Triggers

The publish workflow runs on:

- **Release created** → Publishes to GitHub Packages
- **Tag pushed** (v*) → Publishes to GitHub Packages + creates release
- **Manual dispatch** → Publishes to selected registry

## Package Names

- **GitHub Packages**: `@noodlemind/blink`
- **npm Registry**: `@clype/blink`

The workflow automatically adjusts the package name based on the target registry.

## Troubleshooting

### Permission Errors
- Ensure the repository has "Read and write permissions" for Actions
- Check that packages scope matches your username/organization

### Build Failures
- Verify all tests pass locally: `npm test`
- Check TypeScript compilation: `npm run build`

### Package Installation Issues
- For GitHub Packages, ensure `.npmrc` is configured correctly
- Use `npm login --registry=https://npm.pkg.github.com` if needed

## Quick Start for Users

After publishing, users can install with:

```bash
# Configure registry (one-time setup)
echo "@noodlemind:registry=https://npm.pkg.github.com" >> ~/.npmrc

# Install
npm install -g @noodlemind/blink

# Start using
blink ++ "Hello from GitHub Packages!"
```