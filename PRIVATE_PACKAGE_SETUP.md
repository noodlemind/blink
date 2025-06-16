# Private GitHub Package Setup

This package is configured to publish to your private GitHub Packages registry as `@noodlemind/blink`.

## For Package Maintainers (You)

### Publishing a New Version

1. **Update version**:
   ```bash
   npm version patch  # or minor/major
   ```

2. **Push with tags**:
   ```bash
   git push origin main --tags
   ```

3. The GitHub Actions workflow will automatically:
   - Build and test the package
   - Publish to GitHub Packages under your account
   - Create a GitHub Release

## For Users Installing Your Package

Users need to authenticate with GitHub to install your private package.

### Setup Instructions for Users

1. **Create a Personal Access Token**:
   - Go to https://github.com/settings/tokens/new
   - Name: "npm-packages" 
   - Expiration: Your choice
   - Scopes: Select `read:packages`
   - Click "Generate token" and copy it

2. **Configure npm**:
   ```bash
   # Add authentication
   npm login --scope=@noodlemind --registry=https://npm.pkg.github.com
   # Username: YOUR_GITHUB_USERNAME
   # Password: YOUR_PERSONAL_ACCESS_TOKEN
   # Email: your-email@example.com
   ```

   OR use .npmrc directly:
   ```bash
   echo "//npm.pkg.github.com/:_authToken=YOUR_TOKEN" >> ~/.npmrc
   echo "@noodlemind:registry=https://npm.pkg.github.com" >> ~/.npmrc
   ```

3. **Install the package**:
   ```bash
   npm install -g @noodlemind/blink
   ```

## Making the Repository Private

If you want to make the entire repository private:

1. Go to https://github.com/noodlemind/clype/settings
2. Scroll to "Danger Zone"
3. Click "Change visibility" 
4. Select "Make private"

Note: Private repositories still allow public package access if you want. The package visibility is controlled separately in GitHub Packages settings.

## Package Visibility Settings

To control who can see/install your package:

1. Go to https://github.com/users/noodlemind/packages
2. Find the `blink` package
3. Click on the package name
4. Go to "Package settings"
5. Under "Manage Access", you can:
   - Keep it public (anyone can install with auth)
   - Make it private (only you and collaborators)
   - Grant access to specific users/teams

## Current Configuration

- Package name: `@noodlemind/blink`
- Registry: GitHub Packages (`https://npm.pkg.github.com`)
- Version: 0.1.2
- Visibility: Determined by your GitHub Packages settings

## Quick Test

After setup, users can test with:

```bash
blink --version
blink ++ "Hello from private package!"
```