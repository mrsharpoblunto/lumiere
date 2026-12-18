use crate::helpers::Vec2;

pub struct FlowGrid {
    pub res_x: usize,
    pub res_y: usize,
    pub width: f32,
    pub height: f32,
    pub vectors: Vec<Vec2>,
}

impl FlowGrid {
    pub fn new(width: usize, height: usize, res_x: usize, res_y: usize) -> Self {
        Self {
            res_x,
            res_y,
            width: width as f32,
            height: height as f32,
            vectors: vec![Vec2::new(0.0, -1.0); res_x * res_y],
        }
    }

    #[inline]
    pub fn get_vector(&self, x: f32, y: f32) -> Vec2 {
        let ry = ((y / self.height) * self.res_y as f32)
            .floor()
            .clamp(0.0, (self.res_y - 1) as f32) as usize;
        let rx = ((x / self.width) * self.res_x as f32)
            .floor()
            .clamp(0.0, (self.res_x - 1) as f32) as usize;
        self.vectors[ry * self.res_x + rx]
    }

    #[inline]
    pub fn map<F: FnMut(f32, f32, &mut Vec2)>(&mut self, mut f: F) {
        for y in 0..self.res_y {
            for x in 0..self.res_x {
                let v = &mut self.vectors[y * self.res_x + x];
                f(x as f32, y as f32, v);
            }
        }
    }
}
