use crate::helpers::Vec2;

pub struct FlowGrid {
    pub res_x: usize,
    pub res_y: usize,
    pub width: f64,
    pub height: f64,
    pub vectors: Vec<Vec2>,
}

impl FlowGrid {
    pub fn new(width: usize, height: usize, res_x: usize, res_y: usize) -> Self {
        Self {
            res_x,
            res_y,
            width: width as f64,
            height: height as f64,
            vectors: vec![Vec2::new(0.0, -1.0); res_x * res_y],
        }
    }

    #[inline]
    pub fn get_vector(&self, x: f64, y: f64) -> Vec2 {
        let ry = ((y / self.height) * self.res_y as f64)
            .floor()
            .clamp(0.0, (self.res_y - 1) as f64) as usize;
        let rx = ((x / self.width) * self.res_x as f64)
            .floor()
            .clamp(0.0, (self.res_x - 1) as f64) as usize;
        self.vectors[ry * self.res_x + rx]
    }

    #[inline]
    pub fn map<F: FnMut(f64, f64, &mut Vec2)>(&mut self, mut f: F) {
        for y in 0..self.res_y {
            for x in 0..self.res_x {
                let v = &mut self.vectors[y * self.res_x + x];
                f(x as f64, y as f64, v);
            }
        }
    }
}
