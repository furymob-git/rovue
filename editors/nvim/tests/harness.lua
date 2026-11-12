local M = {
	tests = {},
	afters = {},
	passed = 0,
	failed = 0,
}

function M.test(name, fn)
	table.insert(M.tests, { name = name, fn = fn })
end

function M.after(fn)
	table.insert(M.afters, fn)
end

local function fail(message, level)
	error(message, (level or 1) + 1)
end

function M.eq(actual, expected, message)
	if not vim.deep_equal(actual, expected) then
		fail(
			("%s: expected %s, got %s"):format(message or "values differ", vim.inspect(expected), vim.inspect(actual)),
			2
		)
	end
end

function M.truthy(value, message)
	if not value then
		fail(message or "expected a truthy value", 2)
	end
end

function M.falsy(value, message)
	if value then
		fail(message or "expected a falsy value", 2)
	end
end

function M.run()
	for _, test in ipairs(M.tests) do
		local ok, err = pcall(test.fn)
		if ok then
			M.passed = M.passed + 1
			print(("ok   %s"):format(test.name))
		else
			M.failed = M.failed + 1
			print(("FAIL %s\n     %s"):format(test.name, tostring(err)))
		end
	end
	for _, fn in ipairs(M.afters) do
		pcall(fn)
	end
	print(("\n%d passed, %d failed"):format(M.passed, M.failed))
	if M.failed > 0 then
		vim.cmd("cq")
	end
	vim.cmd("qa!")
end

return M
