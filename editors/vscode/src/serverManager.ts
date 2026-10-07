import * as cp from 'child_process';
import * as net from 'net';
import * as vscode from 'vscode';
import { RovueCli } from './cli';
import { WorkspaceConfig } from './config';

export class RovueServerManager implements vscode.Disposable {
  private readonly statusBarItem: vscode.StatusBarItem;
  private readonly outputChannel: vscode.OutputChannel;
  private serverProcess?: cp.ChildProcess;
  private isServing = false;
  private isStarting = false;
  private isStopping = false;
  private isSyncing = false;
  private pollTimer?: NodeJS.Timeout;
  private readonly disposables: vscode.Disposable[] = [];

  public constructor(
    private readonly config: WorkspaceConfig,
    private readonly cli: RovueCli,
    private readonly onRefreshExplorer?: () => void
  ) {
    this.outputChannel = vscode.window.createOutputChannel('Rovue Server');
    this.statusBarItem = vscode.window.createStatusBarItem(
      'rovue.serverStatus',
      vscode.StatusBarAlignment.Left,
      10
    );
    this.statusBarItem.name = 'Rovue Server';
    this.statusBarItem.command = 'rovue.showServerMenu';

    this.disposables.push(this.outputChannel, this.statusBarItem);

    this.updateStatusBar();
    this.statusBarItem.show();

    // Probe port immediately, then periodically to detect externally managed servers
    void this.checkHealth();
    this.pollTimer = setInterval(() => void this.checkHealth(), 2500);
  }

  public get port(): number {
    return this.config.port;
  }

  public async checkHealth(): Promise<boolean> {
    if (this.isStarting || this.isStopping) {
      return this.isServing;
    }

    const open = await this.probePort(this.port);
    if (this.isServing !== open) {
      this.isServing = open;
      this.updateStatusBar();
    }
    return open;
  }

  public updateStatusBar(): void {
    if (this.isSyncing) {
      this.statusBarItem.text = '$(sync~spin) Rovue: Syncing...';
      this.statusBarItem.tooltip = 'Synchronizing with Roblox Studio... Click for options.';
      this.statusBarItem.backgroundColor = undefined;
      return;
    }

    if (this.isStarting) {
      this.statusBarItem.text = '$(sync~spin) Rovue: Starting...';
      this.statusBarItem.tooltip = `Starting Rovue WebSocket server on port ${this.port}...`;
      this.statusBarItem.backgroundColor = undefined;
      return;
    }

    if (this.isStopping) {
      this.statusBarItem.text = '$(sync~spin) Rovue: Stopping...';
      this.statusBarItem.tooltip = `Stopping Rovue server on port ${this.port}...`;
      this.statusBarItem.backgroundColor = undefined;
      return;
    }

    if (this.isServing) {
      this.statusBarItem.text = `$(radio-tower) Rovue: Serving (${this.port})`;
      this.statusBarItem.tooltip = `Rovue server is active on port ${this.port}.\nClick for server & sync actions.`;
      this.statusBarItem.backgroundColor = undefined;
    } else {
      this.statusBarItem.text = '$(circle-slash) Rovue: Stopped';
      this.statusBarItem.tooltip = `Rovue server is stopped (Port ${this.port}).\nClick to start or sync.`;
      this.statusBarItem.backgroundColor = undefined;
    }
  }

  public async showServerMenu(): Promise<void> {
    const isOnline = await this.checkHealth();

    interface ActionItem extends vscode.QuickPickItem {
      action: () => Promise<void> | void;
    }

    const items: ActionItem[] = [];

    if (!isOnline) {
      items.push({
        label: '$(play) Start Rovue Server',
        description: `Port ${this.port}`,
        detail: 'Launch the background WebSocket server for Roblox Studio',
        action: () => this.startServer()
      });
    } else {
      items.push(
        {
          label: '$(debug-stop) Stop Rovue Server',
          description: `Port ${this.port}`,
          detail: 'Stop the active Rovue server process',
          action: () => this.stopServer()
        },
        {
          label: '$(debug-restart) Restart Rovue Server',
          description: `Port ${this.port}`,
          detail: 'Stop and restart the Rovue server',
          action: () => this.restartServer()
        }
      );
    }

    items.push(
      {
        label: '$(cloud-upload) Push (Disk → Studio)',
        description: 'Manual overwrite',
        detail: 'Push all instances, properties, and scripts from disk into Roblox Studio',
        action: () => this.syncToStudio()
      },
      {
        label: '$(cloud-download) Pull (Studio → Disk)',
        description: 'Manual overwrite',
        detail: 'Pull snapshot from Roblox Studio and overwrite matching instances on disk',
        action: () => this.syncToDisk()
      },
      {
        label: '$(output) Show Server Logs',
        detail: 'Display stdout and stderr logs of the Rovue server',
        action: () => this.showLogs()
      },
      {
        label: '$(gear) Configure Server Port...',
        description: `Current: ${this.port}`,
        detail: 'Change the port used by the Rovue server and extension',
        action: () => this.configurePort()
      }
    );

    if (this.onRefreshExplorer) {
      items.push({
        label: '$(refresh) Refresh Explorer',
        detail: 'Reload local instance tree in the Rovue Explorer',
        action: () => this.onRefreshExplorer!()
      });
    }

    const selected = await vscode.window.showQuickPick(items, {
      title: `Rovue Server & Sync (Status: ${isOnline ? `Serving on port ${this.port}` : 'Stopped'})`,
      placeHolder: 'Select an action'
    });

    if (selected) {
      await selected.action();
    }
  }

  public async startServer(): Promise<void> {
    if (this.isStarting) return;

    const alreadyRunning = await this.probePort(this.port);
    if (alreadyRunning) {
      this.isServing = true;
      this.updateStatusBar();
      void vscode.window.showInformationMessage(`Rovue server is already running on port ${this.port}.`);
      return;
    }

    let executable: string;
    try {
      executable = await this.cli.resolveExecutable();
    } catch (err) {
      void vscode.window.showErrorMessage(`Cannot start Rovue server: ${err instanceof Error ? err.message : String(err)}`);
      return;
    }

    this.isStarting = true;
    this.updateStatusBar();

    const args = ['serve', '--address', '127.0.0.1', '--port', String(this.port)];
    this.log(`[manager] Spawning: ${executable} ${args.join(' ')}`);

    try {
      const child = cp.spawn(executable, args, {
        cwd: this.config.root,
        windowsHide: true
      });

      this.serverProcess = child;

      child.stdout.on('data', (data: Buffer) => {
        this.log(data.toString().trimEnd());
      });

      child.stderr.on('data', (data: Buffer) => {
        this.log(`[stderr] ${data.toString().trimEnd()}`);
      });

      child.on('error', (err) => {
        this.log(`[error] Process error: ${err.message}`);
        this.serverProcess = undefined;
        this.isServing = false;
        this.isStarting = false;
        this.updateStatusBar();
        void vscode.window.showErrorMessage(`Rovue server failed to start: ${err.message}`);
      });

      child.on('exit', (code, signal) => {
        this.log(`[manager] Process exited with code ${code ?? 'none'} (${signal ?? 'no signal'})`);
        this.serverProcess = undefined;
        this.isServing = false;
        this.isStarting = false;
        this.isStopping = false;
        this.updateStatusBar();
      });

      // Wait until server is listening
      const started = await this.waitForPort(this.port, 4000);
      this.isStarting = false;
      this.isServing = started;
      this.updateStatusBar();

      if (started) {
        const item = await vscode.window.showInformationMessage(
          `Rovue server started on port ${this.port}.`,
          'Show Logs'
        );
        if (item === 'Show Logs') {
          this.showLogs();
        }
      } else {
        void vscode.window.showWarningMessage(
          `Rovue server process launched, but port ${this.port} is not yet responding. Check server logs.`,
          'Show Logs'
        ).then((action) => {
          if (action === 'Show Logs') this.showLogs();
        });
      }
    } catch (error) {
      this.isStarting = false;
      this.isServing = false;
      this.updateStatusBar();
      void vscode.window.showErrorMessage(`Failed to start Rovue server: ${error instanceof Error ? error.message : String(error)}`);
    }
  }

  public async stopServer(): Promise<void> {
    if (!this.serverProcess) {
      const open = await this.probePort(this.port);
      if (open) {
        void vscode.window.showInformationMessage(
          `Rovue server on port ${this.port} was launched outside of this VS Code session. Please stop it from its terminal.`
        );
      } else {
        this.isServing = false;
        this.updateStatusBar();
      }
      return;
    }

    this.isStopping = true;
    this.updateStatusBar();
    this.log(`[manager] Stopping Rovue server (PID: ${this.serverProcess.pid})...`);

    const pid = this.serverProcess.pid;
    if (pid) {
      if (process.platform === 'win32') {
        cp.exec(`taskkill /pid ${pid} /T /F`, (err) => {
          if (err) {
            this.serverProcess?.kill();
          }
        });
      } else {
        this.serverProcess.kill('SIGTERM');
      }
    }

    await this.waitForPortClose(this.port, 3000);
    this.serverProcess = undefined;
    this.isStopping = false;
    this.isServing = false;
    this.updateStatusBar();
    this.log('[manager] Rovue server stopped.');
  }

  public async restartServer(): Promise<void> {
    await this.stopServer();
    await this.startServer();
  }

  public async syncToStudio(): Promise<void> {
    const isOnline = await this.checkHealth();
    if (!isOnline) {
      const answer = await vscode.window.showWarningMessage(
        `Rovue server is not running on port ${this.port}. Would you like to start it now to sync?`,
        'Start Server & Sync',
        'Cancel'
      );
      if (answer === 'Start Server & Sync') {
        await this.startServer();
        const ready = await this.probePort(this.port);
        if (!ready) {
          void vscode.window.showErrorMessage('Could not complete sync: Rovue server failed to start.');
          return;
        }
      } else {
        return;
      }
    }

    this.isSyncing = true;
    this.updateStatusBar();

    await vscode.window.withProgress(
      {
        location: vscode.ProgressLocation.Notification,
        title: 'Rovue: Pushing disk project to Roblox Studio...',
        cancellable: false
      },
      async () => {
        try {
          await this.cli.runJson(['push', '--port', String(this.port)]);
          void vscode.window.showInformationMessage('✓ Rovue: Disk project successfully pushed to Roblox Studio.');
        } catch (error) {
          void vscode.window.showErrorMessage(`Rovue Push failed: ${error instanceof Error ? error.message : String(error)}`);
        } finally {
          this.isSyncing = false;
          this.updateStatusBar();
        }
      }
    );
  }

  public async syncToDisk(): Promise<void> {
    const isOnline = await this.checkHealth();
    if (!isOnline) {
      const answer = await vscode.window.showWarningMessage(
        `Rovue server is not running on port ${this.port}. Would you like to start it now to pull?`,
        'Start Server & Pull',
        'Cancel'
      );
      if (answer === 'Start Server & Pull') {
        await this.startServer();
        const ready = await this.probePort(this.port);
        if (!ready) {
          void vscode.window.showErrorMessage('Could not complete pull: Rovue server failed to start.');
          return;
        }
      } else {
        return;
      }
    }

    this.isSyncing = true;
    this.updateStatusBar();

    await vscode.window.withProgress(
      {
        location: vscode.ProgressLocation.Notification,
        title: 'Rovue: Pulling instances from Roblox Studio to disk...',
        cancellable: false
      },
      async () => {
        try {
          await this.cli.runJson(['pull', '--port', String(this.port)]);
          this.onRefreshExplorer?.();
          void vscode.window.showInformationMessage('✓ Rovue: Roblox Studio instances successfully pulled to disk.');
        } catch (error) {
          void vscode.window.showErrorMessage(`Rovue Pull failed: ${error instanceof Error ? error.message : String(error)}`);
        } finally {
          this.isSyncing = false;
          this.updateStatusBar();
        }
      }
    );
  }

  public showLogs(): void {
    this.outputChannel.show(true);
  }

  public async configurePort(): Promise<void> {
    const current = String(this.port);
    const value = await vscode.window.showInputBox({
      title: 'Configure Rovue Server Port',
      prompt: 'Enter the port number for the Rovue WebSocket server (1024-65535)',
      value: current,
      validateInput: (text) => {
        const num = parseInt(text.trim(), 10);
        if (!Number.isFinite(num) || num < 1024 || num > 65535) {
          return 'Please enter a valid port between 1024 and 65535.';
        }
        return null;
      }
    });

    if (!value) return;

    const newPort = parseInt(value.trim(), 10);
    await vscode.workspace.getConfiguration('rovue').update('serverPort', newPort, vscode.ConfigurationTarget.Workspace);
    void vscode.window.showInformationMessage(`Rovue server port set to ${newPort}.`);
    this.updateStatusBar();
    void this.checkHealth();
  }

  public dispose(): void {
    if (this.pollTimer) {
      clearInterval(this.pollTimer);
      this.pollTimer = undefined;
    }

    if (this.serverProcess) {
      const pid = this.serverProcess.pid;
      if (pid) {
        if (process.platform === 'win32') {
          cp.exec(`taskkill /pid ${pid} /T /F`);
        } else {
          this.serverProcess.kill('SIGTERM');
        }
      }
      this.serverProcess = undefined;
    }

    for (const d of this.disposables) {
      d.dispose();
    }
  }

  private log(message: string): void {
    const time = new Date().toLocaleTimeString();
    this.outputChannel.appendLine(`[${time}] ${message}`);
  }

  private probePort(port: number): Promise<boolean> {
    return new Promise((resolve) => {
      const socket = new net.Socket();
      socket.setTimeout(350);

      socket.once('connect', () => {
        socket.destroy();
        resolve(true);
      });

      socket.once('timeout', () => {
        socket.destroy();
        resolve(false);
      });

      socket.once('error', () => {
        socket.destroy();
        resolve(false);
      });

      socket.connect(port, '127.0.0.1');
    });
  }

  private async waitForPort(port: number, timeoutMs: number): Promise<boolean> {
    const start = Date.now();
    while (Date.now() - start < timeoutMs) {
      const open = await this.probePort(port);
      if (open) return true;
      await new Promise((r) => setTimeout(r, 150));
    }
    return false;
  }

  private async waitForPortClose(port: number, timeoutMs: number): Promise<boolean> {
    const start = Date.now();
    while (Date.now() - start < timeoutMs) {
      const open = await this.probePort(port);
      if (!open) return true;
      await new Promise((r) => setTimeout(r, 150));
    }
    return false;
  }
}
