local cube = engine.spawn_cube(0.0, 0.0, 0.0, 0.25, 0.72, 1.0)
local elapsed = 0.0

return {
    update = function(dt)
        elapsed = elapsed + dt
        engine.set_rotation(cube, 0.25, elapsed, 0.0)
    end
}
