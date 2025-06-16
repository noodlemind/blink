# Installing Blink CLI

## Option 1: From GitHub Packages (Recommended)

The package is published to GitHub Packages as `@noodlemind/blink`.

### Setup (One-time)

Configure npm to use GitHub Packages for the `@noodlemind` scope:

```bash
echo "@noodlemind:registry=https://npm.pkg.github.com" >> ~/.npmrc
```

### Install

```bash
npm install -g @noodlemind/blink
```

### Verify Installation

```bash
blink --help
blink ++ "Hello from GitHub Packages!"
```

## Option 2: From Source (Development)

Clone and install from source:

```bash
git clone https://github.com/noodlemind/clype.git
cd clype/blink
npm install --legacy-peer-deps
npm run build
npm install -g .
```

## Option 3: From Tarball (Direct)

Download and install the latest release tarball:

```bash
# Download from GitHub Releases
curl -L https://github.com/noodlemind/clype/releases/download/v0.1.1/clype-blink-0.1.1.tgz -o blink.tgz

# Install globally
npm install -g ./blink.tgz
```

## Troubleshooting

### Permission Issues
If you get permission errors, try:
```bash
sudo npm install -g @noodlemind/blink
```

### Registry Issues
If you get 404 errors, ensure your `.npmrc` is configured correctly:
```bash
cat ~/.npmrc | grep noodlemind
# Should show: @noodlemind:registry=https://npm.pkg.github.com
```

### Authentication Issues
If you need to authenticate with GitHub Packages:
```bash
npm login --registry=https://npm.pkg.github.com
# Username: your-github-username
# Password: your-github-personal-access-token
```

## Alternative: Local Install

You can also install the pre-built package locally:

```bash
# In the blink directory
npm pack
npm install -g ./clype-blink-0.1.0.tgz
```