import * as fs from 'fs';
import * as path from 'path';
import * as vscode from 'vscode';

export type RobloxIcon = vscode.ThemeIcon | vscode.Uri | { light: vscode.Uri; dark: vscode.Uri };

/**
 * Resolves the official Roblox Studio insertable-object icons when Roblox Studio
 * is installed locally. The extension never ships Roblox assets; it reuses the
 * user's installed Studio theme assets and falls back gracefully when absent.
 */
export class RobloxIconManager {
  private darkDirectory?: string;
  private lightDirectory?: string;

  public initialize(): void {
    this.darkDirectory = undefined;
    this.lightDirectory = undefined;

    const localAppData = process.env.LOCALAPPDATA
      || (process.env.USERPROFILE ? path.join(process.env.USERPROFILE, 'AppData', 'Local') : undefined);
    if (!localAppData) return;

    const versionsDirectory = path.join(localAppData, 'Roblox', 'Versions');
    if (!fs.existsSync(versionsDirectory)) return;

    try {
      const versions = fs.readdirSync(versionsDirectory)
        .map((name) => path.join(versionsDirectory, name))
        .filter((directory) => this.isDirectory(directory) && fs.existsSync(path.join(directory, 'RobloxStudioBeta.exe')))
        .sort((left, right) => this.modifiedTime(right) - this.modifiedTime(left));

      for (const versionDirectory of versions) {
        const dark = path.join(versionDirectory, 'content', 'studio_svg_textures', 'Shared', 'InsertableObjects', 'Dark', 'Standard');
        const light = path.join(versionDirectory, 'content', 'studio_svg_textures', 'Shared', 'InsertableObjects', 'Light', 'Standard');
        if (fs.existsSync(dark)) this.darkDirectory = dark;
        if (fs.existsSync(light)) this.lightDirectory = light;
        if (this.darkDirectory || this.lightDirectory) break;
      }
    } catch (error) {
      console.warn('[Rovue] Could not locate Roblox Studio icons.', error);
    }
  }

  public getIcon(className?: string, runContext?: string): RobloxIcon {
    let effectiveClass = className || 'GeneratedFolder';
    if (effectiveClass === 'Script' && runContext?.toLowerCase() === 'client') {
      effectiveClass = 'LocalScript';
    }

    const iconName = `${effectiveClass}.png`;
    const dark = this.findIcon(this.darkDirectory, iconName);
    const light = this.findIcon(this.lightDirectory, iconName);

    if (dark && light) {
      return { dark: vscode.Uri.file(dark), light: vscode.Uri.file(light) };
    }
    if (dark || light) return vscode.Uri.file(dark || light!);

    return new vscode.ThemeIcon(this.fallbackIcon(effectiveClass));
  }

  private findIcon(directory: string | undefined, iconName: string): string | undefined {
    if (!directory) return undefined;
    const candidate = path.join(directory, iconName);
    return fs.existsSync(candidate) ? candidate : undefined;
  }

  private isDirectory(candidate: string): boolean {
    try {
      return fs.statSync(candidate).isDirectory();
    } catch {
      return false;
    }
  }

  private modifiedTime(directory: string): number {
    try {
      return fs.statSync(path.join(directory, 'RobloxStudioBeta.exe')).mtimeMs;
    } catch {
      return 0;
    }
  }

  private fallbackIcon(className: string): string {
    if (className.endsWith('Script')) return 'file-code';
    if (className.endsWith('Gui') || className.endsWith('GuiObject')) return 'layout';
    if (className === 'GeneratedFolder') return 'folder';
    if (className === 'Folder' || className === 'Model') return 'folder';
    if (className === 'Part' || className === 'MeshPart') return 'symbol-structure';
    return 'symbol-property';
  }
}
