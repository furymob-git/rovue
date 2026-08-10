--!strict
--[[
	DiffModal
	Declarative Studio-Native DockWidget UI Component for Structural Differences
--]]

local DiffModal = {}

export type DiffItem = {
	path: string,
	diffType: "ADDED" | "REMOVED" | "MODIFIED",
	details: string,
}

function DiffModal.show(plugin: Plugin, diffItems: { DiffItem }, onChoice: (choice: "KEEP_DISK" | "KEEP_STUDIO") -> ())
	if #diffItems == 0 then
		onChoice("KEEP_DISK")
		return
	end

	local containerTemplate = script:FindFirstChild("Container") :: Frame?
	if not containerTemplate then
		onChoice("KEEP_DISK")
		return
	end

	local widgetInfo = DockWidgetPluginGuiInfo.new(
		Enum.InitialDockState.Float,
		true,
		false,
		520,
		300,
		400,
		200
	)

	local widget = plugin:CreateDockWidgetPluginGui("RovueDiffModalWidget", widgetInfo)
	widget.Title = "Rovue - Structural Differences"

	local container = containerTemplate:Clone()
	container.Parent = widget

	local actions = container:FindFirstChild("Actions")
	local keepDiskBtn = actions and actions:FindFirstChild("KeepDiskBtn") :: TextButton?
	local keepStudioBtn = actions and actions:FindFirstChild("KeepStudioBtn") :: TextButton?

	local cleanup = function(choice: "KEEP_DISK" | "KEEP_STUDIO")
		widget:Destroy()
		onChoice(choice)
	end

	if keepDiskBtn then
		keepDiskBtn.MouseButton1Click:Connect(function()
			cleanup("KEEP_DISK")
		end)
	end

	if keepStudioBtn then
		keepStudioBtn.MouseButton1Click:Connect(function()
			cleanup("KEEP_STUDIO")
		end)
	end
end

return DiffModal
